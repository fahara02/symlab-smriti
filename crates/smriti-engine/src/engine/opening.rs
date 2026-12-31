//! Opening the engine: the places, the run number, the journals merged and replayed, and the
//! places declared and attached.

use super::*;
use crate::keyring::TenantName;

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
        let (keys, spots) = open_keyed(config, epoch)?;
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
            keys,
        };
        engine.replay_volume_log()?;
        engine.start(step, &decisions)?;
        Ok(engine)
    }

    /// Merges the journals, declares, attaches, and runs.
    fn start(&mut self, opening: Step, decisions: &Decisions) -> Result<(), EngineError> {
        let archive_kek = self.keys.require_escrow(&TenantName::archive()).ok();
        crate::key_ledger::record_sealed(&self.home, self.core.last_ms, &self.spots, archive_kek)?;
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
        self.replay(decisions)?;
        self.shelve(smriti_store::Owner::Archive);
        Ok(())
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
}

/// The home's key ring and the places, the sealed ones sealing with it; refused unless the
/// archive's own KEK has a confirmed escrow when a place is sealed.
fn open_keyed(
    config: &EngineConfig,
    epoch: Epoch,
) -> Result<(Arc<KeyRing>, Vec<Spot>), EngineError> {
    let keys = KeyRing::open(&config.home).map_err(EngineError::Keys)?;
    let places = with_home_keys(&config.places, &config.home);
    let spots = open_spots(&places, epoch, &keys)?;
    if spots.iter().any(|spot| spot.spec.tenant_keys.is_some()) {
        let _kek = keys
            .require_escrow(&TenantName::archive())
            .map_err(EngineError::Keys)?;
        keys.start_tracking().map_err(EngineError::Keys)?;
    }
    Ok((keys, spots))
}

/// The places, each sealed one (its own old `seal_key` included) sealing new files with the
/// data keys of the engine's home.
fn with_home_keys(places: &[PlaceSpec], home: &Path) -> Vec<PlaceSpec> {
    places
        .iter()
        .map(|spec| {
            let sealed = spec.tenant_keys.is_some() || spec.seal_key.is_some();
            let mut spec = spec.clone();
            if sealed {
                spec.tenant_keys = Some(home.to_path_buf());
            }
            spec
        })
        .collect()
}

/// Opens every configured place, the sealed ones with the engine's key ring.
fn open_spots(
    places: &[PlaceSpec],
    epoch: Epoch,
    keys: &Arc<KeyRing>,
) -> Result<Vec<Spot>, EngineError> {
    places
        .iter()
        .map(|spec| {
            let store = crate::spot::open_store(spec, u64::from(epoch.0), true, Some(keys))?;
            Ok(Spot {
                spec: spec.clone(),
                store,
                attached: false,
            })
        })
        .collect()
}
