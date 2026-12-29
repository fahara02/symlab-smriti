//! Opening the engine: the places, the run number, the journals merged and replayed, and the
//! places declared and attached.

use super::*;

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
        crate::key_ledger::record_sealed(&self.home, self.core.last_ms, &self.spots)?;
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
    let store = store_of(spec, folder)?;
    let spec = spec.clone();
    Ok(Spot {
        spec,
        store,
        attached: false,
    })
}

/// A folder place as the engine keeps it: sealed when its spec names a seal key, whose escrow
/// bundle must be there and name the same key.
fn store_of(spec: &PlaceSpec, folder: FolderPlace) -> Result<Store, EngineError> {
    let Some(path) = &spec.seal_key else {
        return Ok(Store::Folder(folder));
    };
    let place_error = |error| EngineError::Place {
        place: spec.id,
        error,
    };
    let location = smriti_store::PlaceLocation::Folder(&spec.root);
    let key = smriti_store::SealKey::load(path, location).map_err(place_error)?;
    let Some(bundle) = &spec.seal_escrow else {
        let missing = PlaceError::Sealing(smriti_store::SealFault::EscrowMissing);
        return Err(place_error(missing));
    };
    smriti_store::check_escrow(bundle, &key, location).map_err(place_error)?;
    Ok(Store::Sealed(SealedPlace::new(folder, key)))
}
