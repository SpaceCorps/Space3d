//! Asset requests, asynchronous hull and sound loading, and scene synchronization.

use super::*;

impl Game {
    fn request_hull(&mut self, i: usize) {
        if matches!(self.slots[i], Slot::Idle) {
            let source = self.source.get_or_insert_with(|| default_source(&asset_root())).clone();
            let file = HULLS[i].file;
            self.slots[i] = Slot::Fetch(spawn(async move {
                let glb = source
                    .read(&AssetPath::new(&format!("{file}.glb")))
                    .await
                    .map_err(|e| e.to_string())?;
                // optional: without a baked envelope, one is computed at load time
                let sbe = source.read(&AssetPath::new(&format!("{file}.sbe"))).await.ok();
                Ok((glb, sbe))
            }));
        }
    }

    fn poll_hulls(&mut self, ctx: &mut SystemCtx) {
        for (i, hull) in HULLS.iter().enumerate() {
            match &mut self.slots[i] {
                Slot::Fetch(t) => {
                    if let Some(r) = t.poll() {
                        self.slots[i] = match r {
                            Ok((glb, sbe)) => {
                                let file = hull.file;
                                Slot::Build(spawn_compute(move || build_hull(file, glb, sbe).map(Box::new)))
                            }
                            // no SpaceCorps assets: the engine's test ship stands in for every hull
                            Err(_) => {
                                self.fallback = true;
                                Slot::Build(spawn_compute(|| {
                                    build_hull("ship", FALLBACK_GLB.to_vec(), None).map(Box::new)
                                }))
                            }
                        };
                    }
                }
                Slot::Build(t) => {
                    if let Some(r) = t.poll() {
                        self.slots[i] = match r {
                            Ok(c) => Slot::Ready(Arc::new(upload_hull(*c, ctx.resources))),
                            // an unreadable model: the test ship stands in (the test ship failing
                            // too would be a bug, reported in the panel)
                            Err(e) if !self.fallback_failed => {
                                space3d::tracing::warn!("{}: {e}; using the test ship", hull.file);
                                self.fallback = true;
                                self.fallback_failed = true;
                                Slot::Build(spawn_compute(|| {
                                    build_hull("ship", FALLBACK_GLB.to_vec(), None).map(Box::new)
                                }))
                            }
                            Err(e) => Slot::Failed(e),
                        };
                    }
                }
                _ => {}
            }
        }
    }

    /// Text for the panel while something is missing.
    pub fn loading_text(&self) -> Option<String> {
        let wanted = [self.s.main, self.s.ally, self.s.foe];
        for (k, i) in wanted.iter().enumerate() {
            if k > 0 && !self.s.multi {
                continue;
            }
            match &self.slots[*i] {
                Slot::Ready(_) => {}
                Slot::Failed(e) => return Some(format!("{} : {e}", HULLS[*i].en)),
                _ => return Some(self.tr("Chargement des vaisseaux…", "Loading ships…").to_string()),
            }
        }
        None
    }

    pub(super) fn asset(&self, i: usize) -> Option<Arc<HullAsset>> {
        match &self.slots[i] {
            Slot::Ready(a) => Some(a.clone()),
            _ => None,
        }
    }

    pub(super) fn sync_scene(&mut self, ctx: &mut SystemCtx) {
        let key = (self.s.main, self.s.ally, self.s.foe, self.s.multi);
        if self.wanted != Some(key) {
            self.wanted = Some(key);
            for i in [key.0, key.1, key.2] {
                if matches!(self.slots[i], Slot::Failed(_)) {
                    self.slots[i] = Slot::Idle;
                }
            }
        }
        self.request_hull(key.0);
        if key.3 {
            self.request_hull(key.1);
            self.request_hull(key.2);
        }
        self.poll_hulls(ctx);
        if self.scene_key == Some(key) {
            return;
        }
        let Some(main) = self.asset(key.0) else { return };
        let (ally, foe) = if key.3 {
            let (a, f) = (self.asset(key.1), self.asset(key.2));
            let failed = |g: &Game, i: usize| matches!(g.slots[i], Slot::Failed(_));
            if (a.is_none() && !failed(self, key.1)) || (f.is_none() && !failed(self, key.2)) {
                return;
            }
            (a, f)
        } else {
            (None, None)
        };
        // a changed scene: the Aegis gives the shield back, shots and waves are cleared
        self.aegis_cancel();
        for b in std::mem::take(&mut self.bolts) {
            if let Some(e) = b.trail {
                let _ = ctx.world.despawn(e);
            }
        }
        self.packets.clear();
        self.brk = None;
        if self.state == State::Breaking {
            self.state = State::Down;
        }
        for u in std::mem::take(&mut self.units) {
            let children: Vec<Entity> = ctx
                .world
                .query::<(Entity, &Parent)>()
                .iter()
                .filter(|(_, p)| p.0 == u.root)
                .map(|(e, _)| e)
                .collect();
            for e in children {
                let _ = ctx.world.despawn(e);
            }
            let _ = ctx.world.despawn(u.root);
        }
        let w = main.len * SCALE;
        self.world_len = w;
        let main_s = SCALE;
        let me = main.radii.x.max(main.radii.z) * main_s * MARGIN;
        let mut list = vec![(Role::Main, key.0, main, Vec3::ZERO, main_s, 0.0)];
        for (role, hull, asset, side) in [(Role::Ally, key.1, ally, -1.0f32), (Role::Foe, key.2, foe, 1.0)] {
            if let Some(a) = asset {
                let s = w / a.len;
                let ext = a.radii.x.max(a.radii.z) * s * MARGIN;
                list.push((role, hull, a, Vec3::new(side * (me + ext + w * 0.3), 0.0, 0.0), s, side));
            }
        }
        for (role, hull, asset, pos, s, side) in list {
            let root = spawn_model(ctx.world, &asset.model, Transform::IDENTITY);
            self.units.push(Unit {
                role,
                hull,
                root,
                asset,
                pos,
                s,
                side,
                model: Mat4::IDENTITY,
                impacts: Vec::new(),
            });
        }
        self.scene_key = Some(key);
        self.orbit_dist = 0.0;
        self.update_transforms(ctx);
    }

    pub(super) fn update_transforms(&mut self, ctx: &mut SystemCtx) {
        let rot = Quat::from_rotation_y(self.spin);
        for u in &mut self.units {
            u.model = Mat4::from_scale_rotation_translation(Vec3::splat(u.s), rot, u.pos);
            if let Ok(mut t) = ctx.world.get::<&mut Transform>(u.root) {
                t.translation = u.pos - rot * (u.asset.center * u.s);
                t.rotation = rot;
                t.scale = Vec3::splat(u.s);
            }
        }
    }
    pub(super) fn poll_sounds(&mut self) {
        if self.sound_fetch.is_none() && self.sound_task.is_none() && self.sounds.is_empty() && !self.sounds_tried {
            self.sounds_tried = true;
            let source = self.source.get_or_insert_with(|| default_source(&asset_root())).clone();
            self.sound_fetch = Some(spawn(async move {
                let mut files = Vec::new();
                for name in SFX_NAMES {
                    if let Ok(bytes) = source.read(&AssetPath::new(&format!("sfx/{name}.mp3"))).await {
                        files.push((name, bytes));
                    }
                }
                files
            }));
        }
        if let Some(t) = &mut self.sound_fetch
            && let Some(files) = t.poll()
        {
            self.sound_fetch = None;
            self.sound_task = Some(spawn_compute(move || {
                let mut map: HashMap<String, Vec<StaticSoundData>> = HashMap::new();
                for (name, bytes) in files {
                    // "hit_shield_2" → variant of "hit_shield"
                    let base = match name.rsplit_once('_') {
                        Some((b, n)) if n.chars().all(|c| c.is_ascii_digit()) => b,
                        _ => name,
                    };
                    if let Ok(s) = space3d::audio::decode(bytes) {
                        map.entry(base.to_string()).or_default().push(s);
                    }
                }
                map
            }));
        }
        if let Some(t) = &mut self.sound_task
            && let Some(map) = t.poll()
        {
            self.sounds = map;
            self.sound_task = None;
        }
    }
}
