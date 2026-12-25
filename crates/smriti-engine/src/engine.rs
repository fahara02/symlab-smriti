//! The engine: an archive and its places. It opens the places, merges their journals into the
//! archive, declares and attaches the places, and then carries out the archive's wishes one at
//! a time, feeding every answer back, until nothing is left to do.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::Duration;

use smriti_core::{
    Answer, Archive, Command, Decision, Epoch, GovernanceBook, LabelLookup, MergeInput, ObjectId,
    ObjectRecord, PlaceChange, PlaceId, PlaceTable, Refused, Settings, Source, Step, TimeMs, Wish,
    WishAnswer, WishId, WishKind,
};
use smriti_layout::LayoutError;
use smriti_layout::adopted::{self, AdoptConfig, ForeignDigestChecker, Found};
use smriti_layout::native::{self, manifest::ObjectManifest};
use smriti_store::{FolderPlace, FolderSetup, Place, PlaceError, RemovablePlace};

use crate::clock::HostClock;
use crate::config::{EngineConfig, PlaceSpec};
use crate::decisions::Decisions;
use crate::error::EngineError;
use crate::head::{HeadFile, HeadMark, newest_in};
use crate::home::{self, INDEX_FILE};
use crate::ids::{Sha256Chain, store_place};
use crate::index::{Index, IndexLimits};
use crate::journal;
use crate::pickup::{Offer, Pickup};
use crate::report::{AdoptReport, Report};
use crate::volume::Volumes;

/// Offers given before the engine carries out what they caused, so that one journal record
/// carries the facts of many objects.
const OFFER_BATCH: u64 = 256;
/// The folder of the index's pages in the engine's folder: a cache, emptied at every opening.
const INDEX_PAGES_FOLDER: &str = "index-pages";

/// One place as the engine holds it.
pub(crate) struct Spot {
    /// How it was configured.
    pub spec: PlaceSpec,
    /// The place itself.
    pub store: Store,
    /// Whether the archive was told it is reachable.
    pub attached: bool,
}

/// The place a spot stands for.
pub(crate) enum Store {
    /// A folder place, open while the engine runs.
    Folder(FolderPlace),
    /// A removable volume: open while it is attached, none while it is away.
    Volume(Option<RemovablePlace>),
}

impl Spot {
    /// The place, when it is at hand.
    pub fn place(&self) -> Option<&dyn Place> {
        match &self.store {
            Store::Folder(folder) => Some(folder),
            Store::Volume(volume) => volume.as_ref().map(|volume| -> &dyn Place { volume }),
        }
    }

    /// The folder place, or the folder place under the volume, when it is at hand.
    pub fn folder(&self) -> Option<&FolderPlace> {
        match &self.store {
            Store::Folder(folder) => Some(folder),
            Store::Volume(volume) => volume.as_ref().map(RemovablePlace::folder),
        }
    }
}

/// A write the core began: where its bytes come from and the manifest its copy will carry.
pub(crate) struct Staged {
    /// The object.
    pub object: ObjectId,
    /// Where the bytes come from.
    pub source: Source,
    /// The manifest.
    pub manifest: ObjectManifest,
}

/// The archive and everything that follows its steps.
pub(crate) struct Core {
    /// The archive.
    pub archive: Archive<Sha256Chain>,
    /// The index, folded from committed facts.
    pub index: Index,
    /// Objects offered and not yet decided.
    pub pickup: Pickup,
    /// Writes begun, by the id of their `WriteTemp` wish.
    pub staged: BTreeMap<WishId, Staged>,
    /// Wishes not yet carried out, in the order given.
    pub queue: VecDeque<Wish>,
    /// What happened.
    pub report: Report,
    /// The governance book, folded from committed facts.
    pub book: GovernanceBook,
    clock: Box<dyn HostClock>,
    last_ms: u64,
    next_deadline: Option<TimeMs>,
    /// The head file outside the archive, written after every commit, when anchored.
    pub head: Option<HeadFile>,
    /// The newest record committed or replayed.
    pub latest: Option<HeadMark>,
}

impl Core {
    /// The moment of the next command: the host's clock, but always at least one millisecond
    /// after the last moment given, so that no two commands share a moment (a fact about a copy
    /// wins only over an older one, and a rewrite must be newer than the check that found the
    /// copy missing). The engine's moments may so run ahead of the host's clock by up to one
    /// millisecond per command; times left are measured in the engine's moments, which pass at
    /// least as fast as the host's, so they are never longer than the real time left.
    fn now(&mut self) -> TimeMs {
        self.last_ms = self.clock.now_ms().max(self.last_ms.saturating_add(1));
        TimeMs(self.last_ms)
    }

    /// The host's present moment, in milliseconds, for the ages of removable volumes.
    pub fn host_now_ms(&self) -> u64 {
        self.clock.now_ms()
    }

    /// Gives the archive one command and takes everything its step caused.
    pub fn step(&mut self, command: &Command) -> Result<Answer, EngineError> {
        let now = self.now();
        let step = self.archive.step(now, command);
        self.report.steps = self.report.steps.saturating_add(1);
        self.take(step)
    }

    /// Gives a command the archive must take.
    pub(crate) fn expect_taken(
        &mut self,
        command: &Command,
        what: &'static str,
    ) -> Result<(), EngineError> {
        match self.step(command)? {
            Answer::Taken | Answer::AlreadyHad => Ok(()),
            answer @ (Answer::Refused(_) | Answer::Fault(_)) => {
                Err(EngineError::Refused { what, answer })
            }
        }
    }

    /// Folds a step into the index, counts its events, and queues its wishes.
    fn take(&mut self, step: Step) -> Result<Answer, EngineError> {
        if let Answer::Fault(fault) = step.answer {
            return Err(EngineError::Fault(fault));
        }
        self.index.take_step(&step)?;
        crate::governance::fold_book(&mut self.book, &step);
        self.follow_head(&step)?;
        for event in &step.events {
            self.report.note(&event.kind);
            self.pickup.note(&event.kind);
        }
        self.report.fail(&step.failures);
        for wish in step.wishes {
            self.queue_wish(wish);
        }
        self.next_deadline = step.next_deadline;
        Ok(step.answer)
    }

    /// Notes the newest record of a step; after a commit, writes it to the head file.
    fn follow_head(&mut self, step: &Step) -> Result<(), EngineError> {
        let (newest, committed) = newest_in(step, self.archive.writer());
        if newest <= self.latest {
            return Ok(());
        }
        self.latest = newest;
        if let (true, Some(file), Some(mark)) = (committed, &self.head, newest) {
            file.write(&mark)?;
        }
        Ok(())
    }

    /// Queues a wish; a `Forget` drops the wish it names if it is still waiting.
    fn queue_wish(&mut self, wish: Wish) {
        match wish.kind {
            WishKind::Forget { wish: gone } => {
                self.queue.retain(|waiting| waiting.id != gone);
                let _dropped = self.staged.remove(&gone);
            }
            WishKind::ReadJournals => {}
            WishKind::Compare { .. }
            | WishKind::Pull { .. }
            | WishKind::WriteTemp { .. }
            | WishKind::SyncFile { .. }
            | WishKind::Publish { .. }
            | WishKind::SyncFolder { .. }
            | WishKind::ReadBack { .. }
            | WishKind::Check { .. }
            | WishKind::SetAside { .. }
            | WishKind::Hold { .. }
            | WishKind::Remove { .. }
            | WishKind::AppendJournal { .. }
            | WishKind::ShipJournal { .. }
            | WishKind::Scan { .. }
            | WishKind::Fetch { .. }
            | WishKind::CleanTemps { .. } => self.queue.push_back(wish),
        }
    }

    /// The moment queries judge by: the host's clock, never before the last moment given.
    pub fn moment(&self) -> TimeMs {
        TimeMs(self.clock.now_ms().max(self.last_ms))
    }

    /// True when the archive's next deadline has come.
    fn deadline_due(&self) -> bool {
        let now = self.clock.now_ms().max(self.last_ms);
        self.next_deadline.is_some_and(|deadline| deadline.0 <= now)
    }

    /// The time left before `not_after`, measured in the engine's moments; none once it has
    /// come.
    pub fn remaining(&self, not_after: TimeMs) -> Option<Duration> {
        let now = self.clock.now_ms().max(self.last_ms);
        not_after
            .0
            .checked_sub(now)
            .filter(|left| *left > 0)
            .map(Duration::from_millis)
    }
}

/// An archive running against folder places.
pub struct Engine {
    pub(crate) core: Core,
    pub(crate) spots: Vec<Spot>,
    pub(crate) settings: Settings,
    pub(crate) epoch: Epoch,
    home: PathBuf,
    offers_since_run: u64,
    /// Labels for the selectors of rules and holds, when the host gives its own; otherwise the
    /// index's labels.
    pub(crate) label_override: Option<Box<dyn LabelLookup>>,
    /// What the engine knows of removable volumes.
    pub(crate) volumes: Volumes,
}

impl Engine {
    /// Opens the places (making a folder a place if it is not one yet), takes the next run
    /// number, merges every place's journal into the archive, declares what the journal does
    /// not know yet, attaches every place, and carries out what follows.
    pub fn open(config: &EngineConfig, clock: Box<dyn HostClock>) -> Result<Engine, EngineError> {
        Engine::open_with(config, clock, None)
    }

    /// Opens, with the head file to follow, if any.
    pub(crate) fn open_with(
        config: &EngineConfig,
        clock: Box<dyn HostClock>,
        head: Option<HeadFile>,
    ) -> Result<Engine, EngineError> {
        let epoch = home::next_epoch(&config.home)?;
        let spots = open_spots(&config.places, epoch)?;
        let decisions = Decisions::load(&place_list(&spots))?;
        let mut draft = config.settings.clone();
        draft.writer = decisions.writer_for(draft.writer);
        let settings = Settings::check(&draft).map_err(EngineError::Settings)?;
        let now = TimeMs(clock.now_ms());
        let (archive, step) = Archive::open(settings.clone(), Sha256Chain, now, epoch);
        let core = Core {
            archive,
            index: Index::new(
                Some(config.home.join(INDEX_PAGES_FOLDER)),
                IndexLimits::default(),
            ),
            pickup: Pickup::default(),
            staged: BTreeMap::new(),
            queue: VecDeque::new(),
            report: Report::default(),
            book: GovernanceBook::default(),
            clock,
            last_ms: now.0,
            next_deadline: None,
            head,
            latest: None,
        };
        let mut engine = Engine {
            core,
            spots,
            settings,
            epoch,
            home: config.home.clone(),
            offers_since_run: 0,
            label_override: None,
            volumes: Volumes::default(),
        };
        engine.replay_volume_log()?;
        engine.start(step, &decisions)?;
        Ok(engine)
    }

    /// Merges the journals, declares, attaches, and runs.
    fn start(&mut self, opening: Step, decisions: &Decisions) -> Result<(), EngineError> {
        let read = opening
            .wishes
            .iter()
            .find(|wish| matches!(wish.kind, WishKind::ReadJournals))
            .map(|wish| wish.id);
        let _answer = self.core.take(opening)?;
        self.merge_journals(decisions)?;
        if let Some(wish) = read {
            let answer = WishAnswer::Done;
            let _answer = self.core.step(&Command::Answer { wish, answer })?;
        }
        if let Some(stop) = self.core.archive.stop() {
            return Err(EngineError::Stopped(stop));
        }
        for command in declarations(&self.spots, self.core.archive.places()) {
            self.core.expect_taken(&command, "declaration")?;
        }
        // A removable volume is attached when the host says it is mounted, never at start.
        let places: Vec<PlaceId> = self
            .spots
            .iter()
            .filter(|spot| spot.spec.volume.is_none())
            .map(|spot| spot.spec.id)
            .collect();
        for place in places {
            self.attach(place)?;
        }
        self.run_until_idle()?;
        self.replay(decisions)
    }

    /// Gives the archive again the corrections a person kept from both readings, once.
    fn replay(&mut self, decisions: &Decisions) -> Result<(), EngineError> {
        for decision in decisions.pending_replays() {
            for correction in &decision.replay {
                let _answer = self.core.step(&Command::Decide(*correction))?;
            }
            self.run_until_idle()?;
            for place in self.spots.iter().filter_map(Spot::place) {
                crate::decisions::mark_applied(place, &decision)?;
            }
        }
        Ok(())
    }

    /// Sends every record of every place's journal to the archive, in rounds, then the end.
    fn merge_journals(&mut self, decisions: &Decisions) -> Result<(), EngineError> {
        let places = place_list(&self.spots);
        let core = &mut self.core;
        let mut failed: Option<EngineError> = None;
        journal::for_each_round(&places, &mut |round| {
            if left_out(decisions, &round) {
                return ControlFlow::Continue(());
            }
            match core.expect_taken(&Command::Merge(round), "merge") {
                Ok(()) => ControlFlow::Continue(()),
                Err(error) => {
                    failed = Some(error);
                    ControlFlow::Break(())
                }
            }
        })
        .map_err(EngineError::Journal)?;
        if let Some(error) = failed {
            return Err(error);
        }
        core.expect_taken(&Command::Merge(MergeInput::End), "merge end")
    }

    /// Carries out every waiting wish, and ticks when the archive's deadline has come, until
    /// nothing waits.
    pub fn run_until_idle(&mut self) -> Result<(), EngineError> {
        loop {
            while let Some(wish) = self.core.queue.pop_front() {
                self.core.report.wishes = self.core.report.wishes.saturating_add(1);
                if let Some(answer) = self.carry_out(&wish) {
                    let wish = wish.id;
                    let _answer = self.core.step(&Command::Answer { wish, answer })?;
                }
            }
            if !self.core.deadline_due() {
                return Ok(());
            }
            let _answer = self.core.step(&Command::Tick)?;
            if self.core.queue.is_empty() {
                return Ok(());
            }
        }
    }

    /// Offers one object. A full intake is emptied first by running; an offer the archive
    /// refuses leaves the pick-up place.
    pub fn offer(&mut self, offer: Offer) -> Result<Answer, EngineError> {
        let object = offer.object();
        let command = Command::Accept(offer.incoming());
        self.core.pickup.insert(offer);
        self.core.report.offered = self.core.report.offered.saturating_add(1);
        let mut answer = self.core.step(&command)?;
        if is_busy(answer) {
            self.run_until_idle()?;
            answer = self.core.step(&command)?;
        }
        if matches!(answer, Answer::Refused(_)) {
            self.core.pickup.remove(object);
        }
        self.offers_since_run = self.offers_since_run.saturating_add(1);
        if self.offers_since_run >= OFFER_BATCH {
            self.offers_since_run = 0;
            self.run_until_idle()?;
        }
        Ok(answer)
    }

    /// Adopts the tree at `root`: every data file is offered, in the walk's order, and kept at
    /// the places; the tree itself is never written. A file whose manifest states another hash
    /// than it has is held back for a person.
    pub fn adopt_tree(
        &mut self,
        root: &Path,
        config: &AdoptConfig,
        checker: Option<&dyn ForeignDigestChecker>,
    ) -> Result<AdoptReport, EngineError> {
        let mut report = AdoptReport::default();
        let mut failed: Option<EngineError> = None;
        let walk = adopted::adopt(root, config, checker, &mut |found| match self.take_found(
            root,
            found,
            &mut report,
        ) {
            Ok(()) => ControlFlow::Continue(()),
            Err(error) => {
                failed = Some(error);
                ControlFlow::Break(())
            }
        })?;
        if let Some(error) = failed {
            return Err(error);
        }
        self.run_until_idle()?;
        report.walk = walk;
        Ok(report)
    }

    /// Offers one thing the walk found, if it is an object whose stated hashes agree.
    fn take_found(
        &mut self,
        root: &Path,
        found: Found,
        report: &mut AdoptReport,
    ) -> Result<(), EngineError> {
        let Found::Object(entry) = found else {
            report.not_objects = report.not_objects.saturating_add(1);
            return Ok(());
        };
        let differs = entry.stated_whole == adopted::DigestCheck::Differs
            || entry.foreign_check == adopted::ForeignCheck::Differs;
        if differs {
            report.held_back = report.held_back.saturating_add(1);
            return Ok(());
        }
        let _answer = self.offer(Offer::from_adopted(root, &entry))?;
        report.offered = report.offered.saturating_add(1);
        Ok(())
    }

    /// Gives the archive a person's decision, then runs.
    pub fn decide(&mut self, decision: Decision) -> Result<Answer, EngineError> {
        let answer = self.core.step(&Command::Decide(decision))?;
        self.run_until_idle()?;
        Ok(answer)
    }

    /// Tells the archive that `place` is reachable, with this run as its holder's boot.
    pub fn attach(&mut self, place: PlaceId) -> Result<(), EngineError> {
        let Some(spot) = self.spots.iter_mut().find(|spot| spot.spec.id == place) else {
            let answer = Answer::Refused(Refused::UnknownPlace);
            return Err(EngineError::Refused {
                what: "attach",
                answer,
            });
        };
        spot.attached = true;
        let holder_boot = u64::from(self.epoch.0);
        let change = PlaceChange::Attached { place, holder_boot };
        self.core.expect_taken(&Command::Place(change), "attach")
    }

    /// Tells the archive that `place` is not reachable; nothing is sent there until attached.
    pub fn set_away(&mut self, place: PlaceId) -> Result<(), EngineError> {
        if let Some(spot) = self.spots.iter_mut().find(|spot| spot.spec.id == place) {
            spot.attached = false;
        }
        let change = PlaceChange::Away { place };
        self.core.expect_taken(&Command::Place(change), "away")
    }

    /// The index's record of `object`.
    pub fn record(&self, object: ObjectId) -> Result<Option<ObjectRecord>, EngineError> {
        Ok(self.core.index.record(object)?)
    }

    /// The index.
    pub fn index(&self) -> &Index {
        &self.core.index
    }

    /// The archive.
    pub fn archive(&self) -> &Archive<Sha256Chain> {
        &self.core.archive
    }

    /// What happened since the engine opened.
    pub fn report(&self) -> &Report {
        &self.core.report
    }

    /// The archive's next deadline, in the engine's moments: when a tick has work to do.
    pub fn next_deadline(&self) -> Option<TimeMs> {
        self.core.next_deadline
    }

    /// This run's number.
    pub fn epoch(&self) -> Epoch {
        self.epoch
    }

    /// The folder place with id `place`.
    pub fn place(&self, place: PlaceId) -> Option<&FolderPlace> {
        let spot = self.spots.iter().find(|spot| spot.spec.id == place)?;
        spot.folder()
    }

    /// Runs until idle, then writes the index file in the engine's folder and returns its path.
    pub fn close(mut self) -> Result<PathBuf, EngineError> {
        self.run_until_idle()?;
        let path = self.home.join(INDEX_FILE);
        self.core.index.write_file(&path)?;
        Ok(path)
    }
}

/// True for the refusals that mean "full for now".
fn is_busy(answer: Answer) -> bool {
    matches!(
        answer,
        Answer::Refused(Refused::QueueFull(_) | Refused::JournalBusy)
    )
}

/// Every place, seen through the place interface.
fn place_list(spots: &[Spot]) -> Vec<&dyn Place> {
    spots.iter().filter_map(Spot::place).collect()
}

/// True for a round a person's deferral keeps out of the merge.
pub(crate) fn left_out(decisions: &Decisions, round: &MergeInput) -> bool {
    match round {
        MergeInput::Round { number, writer, .. } => decisions.left_out(number.0, *writer),
        MergeInput::End => false,
    }
}

/// A folder place seen through the place interface.
pub(crate) fn as_place(folder: &FolderPlace) -> &dyn Place {
    folder
}

/// Opens every configured place.
fn open_spots(places: &[PlaceSpec], epoch: Epoch) -> Result<Vec<Spot>, EngineError> {
    places.iter().map(|spec| open_spot(spec, epoch)).collect()
}

/// Opens the place at `spec.root`, making the folder (and the place) if needed, and lays down
/// the native layout's declarations.
fn open_spot(spec: &PlaceSpec, epoch: Epoch) -> Result<Spot, EngineError> {
    let place_error = |error| EngineError::Place {
        place: spec.id,
        error,
    };
    if spec.volume.is_some() {
        let spec = spec.clone();
        let store = Store::Volume(None);
        return Ok(Spot {
            spec,
            store,
            attached: false,
        });
    }
    fs::create_dir_all(&spec.root).map_err(EngineError::home("create place folder"))?;
    let setup = FolderSetup::new(u64::from(epoch.0));
    let folder = match FolderPlace::open(&spec.root, setup.clone()) {
        Ok(folder) => Ok(folder),
        Err(PlaceError::NotAPlace) => FolderPlace::create(&spec.root, store_place(spec.id), setup),
        Err(error) => Err(error),
    }
    .map_err(place_error)?;
    if folder.id() != store_place(spec.id) {
        let found = folder.id();
        return Err(EngineError::WrongPlace {
            expected: spec.id,
            found,
        });
    }
    native::init(&folder).map_err(|error: LayoutError| EngineError::Layout(error))?;
    let spec = spec.clone();
    Ok(Spot {
        spec,
        store: Store::Folder(folder),
        attached: false,
    })
}

/// The declarations the place table lacks: every domain node once, parents first, and every
/// place.
pub(crate) fn declarations(spots: &[Spot], table: &PlaceTable) -> Vec<Command> {
    let mut seen = BTreeSet::new();
    let mut commands = Vec::new();
    for spot in spots {
        for node in spot.spec.domain_declarations() {
            if table.domain(node.node).is_none() && seen.insert(node.node) {
                commands.push(Command::DeclareDomain(node));
            }
        }
        if table.place(spot.spec.id).is_none() {
            commands.push(Command::DeclarePlace(spot.spec.place_declaration()));
        }
    }
    for spot in spots {
        let attributes = spot.spec.place_attributes();
        if table.attributes(spot.spec.id) != attributes {
            commands.push(Command::DescribePlace(attributes));
        }
    }
    commands
}
