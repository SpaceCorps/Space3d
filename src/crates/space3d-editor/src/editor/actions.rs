use super::*;
use space3d_tasks::Task;

impl Tools<'_> {
    /// Whether [`Self::undo`] has a step to take. Hosted and playing, the edits from before
    /// Play are not offered: undone now, Stop would bring them back without their undo steps.
    pub(crate) fn can_undo(&self) -> bool {
        let floor = match &self.state.play {
            Some(session) if self.state.hosted => session.history.len,
            _ => 0,
        };
        self.history.undo_len() > floor
    }

    /// Whether [`Self::redo`] has a step to take (hosted, not while playing).
    pub(crate) fn can_redo(&self) -> bool {
        self.history.can_redo() && !(self.state.hosted && self.state.is_playing())
    }

    /// Undo one step. `false` when there is none to take.
    pub(crate) fn undo(&mut self, sys: &mut SystemCtx) -> bool {
        if !self.can_undo() {
            self.state.set_status(if self.history.can_undo() {
                "stop to undo the edits made before Play"
            } else {
                "nothing to undo"
            });
            return false;
        }
        let label = with_registry(sys, |w, r, _| self.history.undo(w, r)).flatten();
        match label {
            Some(l) => {
                self.state.set_status(format!("undo: {l}"));
                true
            }
            None => false,
        }
    }

    pub(crate) fn redo(&mut self, sys: &mut SystemCtx) {
        let label = with_registry(sys, |w, r, _| self.history.redo(w, r)).flatten();
        match label {
            Some(l) => self.state.set_status(format!("redo: {l}")),
            None => self.state.set_status("nothing to redo"),
        }
    }

    /// Serialize the scene now (it needs the world) and encode + write it in the background.
    /// Hosted, the host system sends it to the page instead.
    pub(super) fn save_scene(&mut self, sys: &mut SystemCtx) {
        if self.state.hosted {
            self.state.save_requested = true;
            return;
        }
        let path = self.state.scene_path.clone();
        if self.state.is_reading() {
            self.state.save_requested = true;
            self.state.set_status(format!("reading {path} before it is saved..."));
            return;
        }
        if let Some(why) = self.state.refuse_save.get(&path).cloned() {
            self.state.set_status(why);
            return;
        }
        let result = with_registry(sys, |w, r, _| {
            scene_ops::save_scene(w, r).map(|scene| (scene, scene_ops::session_only_render_state(w, r)))
        });
        match result {
            Some(Ok((scene, session_only))) => {
                let format = SceneFormat::from_path(&path);
                let note = if session_only > 0 {
                    format!(
                        " · {session_only} entities have a mesh without MeshSource or a texture: \
                         kept in this session only"
                    )
                } else {
                    String::new()
                };
                self.state.set_status(format!("saving {path}..."));
                self.state.scene_writes.push(
                    note,
                    write_file_with(path, move || scene.to_bytes(format).map_err(|e| e.to_string())),
                );
            }
            Some(Err(e)) => self.state.set_status(format!("save failed: {e}")),
            None => self.state.set_status("no component registry"),
        }
    }

    /// Read + parse the scene file in the background; [`Self::poll_io`] swaps it in.
    pub(super) fn open_scene(&mut self, sys: &mut SystemCtx) {
        if self.state.hosted {
            self.state.set_status("the page around the editor opens scenes");
            return;
        }
        self.stop(sys);
        let path = self.state.scene_path.clone();
        self.state.set_status(format!("loading {path}..."));
        self.state.scene_reads.push(path.clone(), read_scene(path));
    }

    /// After the game's own start: it loads its scene without the editor, which goes by ids and will
    /// write the file anew. So it gives every entity an id of its own, and reads the file that the scene
    /// is saved to, to know what of it is not there.
    pub(super) fn look_at_the_start(&mut self, sys: &mut SystemCtx) {
        if std::mem::replace(&mut self.state.started, true) {
            return;
        }
        let told = scene_ops::renew_repeated_in(sys.world);
        if !told.is_empty() {
            self.state.set_status(in_a_line(&told));
        }
        // (A page sends its file.)
        if !self.state.hosted {
            let path = self.state.scene_path.clone();
            self.state.start_reads.push(path.clone(), read_scene(path));
        }
    }

    /// The file that the game's scene is from was read.
    fn compare_with_the_start(&mut self, sys: &mut SystemCtx, path: String, file: SceneFile) {
        let result = with_registry(sys, |w, r, _| {
            let (scene, renewed) = file.checked(r)?;
            scene_ops::mended_by_the_game(w, r, &scene, &renewed).map_err(|e| e.to_string())
        });
        match result {
            Some(Ok(mended)) if mended.is_empty() => {}
            Some(Ok(mended)) => self.state.set_status(format!("{path}: {}", in_a_line(&mended))),
            Some(Err(e)) => {
                self.refuse_to_save(&path, &e);
                self.state.set_status(format!("{path} cannot be saved: {e}"));
            }
            None => {}
        }
    }

    /// Not all that is in the file is in the scene: saving there would lose it.
    fn refuse_to_save(&mut self, path: &str, why: &str) {
        let why = format!(
            "not saved: {path}: {why}, and saving would replace the file. Mend it and open it again, or save to \
             another one"
        );
        self.state.refuse_save.insert(path.to_owned(), why);
    }

    pub(super) fn new_scene(&mut self, sys: &mut SystemCtx) {
        self.stop(sys);
        with_registry(sys, |w, r, res| {
            scene_ops::clear_scene(w, r, res.get_mut::<RenderAssets>())
        });
        self.history.clear();
        self.state.select(None);
        self.free_unused_textures(sys);
        self.state.set_status("new scene");
    }

    /// Free editor-uploaded textures no material uses (only valid right after the undo history
    /// was cleared: history entries may reference textures).
    pub(crate) fn free_unused_textures(&mut self, sys: &mut SystemCtx) {
        let used: HashSet<TextureHandle> = sys
            .world
            .query::<&Material>()
            .iter()
            .filter_map(|m| m.base_color_texture)
            .collect();
        let Some(assets) = sys.resources.get_mut::<RenderAssets>() else {
            return;
        };
        self.state.owned_textures.retain(|t| {
            let keep = used.contains(t);
            if !keep {
                assets.remove_texture(*t);
            }
            keep
        });
        if self
            .state
            .applied_texture
            .is_some_and(|(_, t)| !self.state.owned_textures.contains(&t))
        {
            self.state.applied_texture = None;
        }
    }

    pub(super) fn poll_io(&mut self, sys: &mut SystemCtx) {
        for (path, read) in self.state.start_reads.poll() {
            match read {
                Ok(file) => self.compare_with_the_start(sys, path, file),
                // The first save makes it.
                Err(e) => tracing::debug!("editor: no scene file: {e}"),
            }
        }
        for (path, loaded) in self.state.scene_reads.poll() {
            match loaded {
                Ok(file) => {
                    let result = with_registry(sys, |w, r, res| {
                        let (scene, renewed) = file.checked(r)?;
                        let spawned = scene_ops::load_scene(w, r, res.get_mut::<RenderAssets>(), &scene)
                            .map_err(|e| e.to_string())?;
                        Ok::<_, String>((spawned.len(), scene_ops::mended(w, r, &scene, &spawned, &renewed)))
                    });
                    match result {
                        Some(Ok((entities, mended))) => {
                            self.history.clear();
                            self.state.select(None);
                            self.free_unused_textures(sys);
                            self.state.refuse_save.remove(&path);
                            let mut status = format!("loaded {path} ({entities} entities)");
                            if !mended.is_empty() {
                                status += &format!(" · {}", in_a_line(&mended));
                            }
                            self.state.set_status(status);
                        }
                        Some(Err(e)) => {
                            self.refuse_to_save(&path, &e);
                            self.state.set_status(format!("load failed: {path}: {e}"));
                        }
                        None => self.state.set_status("no component registry"),
                    }
                }
                Err(e) => self.state.set_status(format!("load failed: {e}")),
            }
        }
        if !self.state.hosted && self.state.save_requested && !self.state.is_reading() {
            self.state.save_requested = false;
            self.save_scene(sys);
        }
        for (note, result) in self.state.scene_writes.poll() {
            let msg = match result {
                Ok(msg) => msg + &note,
                Err(e) => format!("save failed: {e}"),
            };
            self.state.set_status(msg);
        }
        for (path, loaded) in self.state.layout_reads.poll() {
            match loaded {
                Ok(layout) => {
                    let layout = layout.sanitize();
                    self.state.layout_saved = serde_json::to_string(&layout).unwrap_or_default();
                    self.state.layout = layout;
                    for (id, _, area) in BUILTIN_TABS {
                        self.state.layout.ensure(id, area);
                    }
                    self.state.apply_sizes = true;
                    tracing::info!("editor: layout loaded from {path}");
                }
                // No layout file yet (first run): keep the default.
                Err(e) => tracing::debug!("editor: no layout: {e}"),
            }
        }
        for (label, loaded) in self.state.project_reads.poll() {
            match loaded {
                Ok(p) => {
                    self.state.project = p.sanitized();
                    self.apply_project(sys);
                    self.state
                        .set_status(format!("project settings loaded from {}", self.state.project_path));
                }
                Err(e) if label == "startup" => tracing::debug!("editor: no project settings: {e}"),
                Err(e) => self.state.set_status(format!("project settings: {e}")),
            }
        }
        for (_, result) in self.state.other_writes.poll() {
            match result {
                Ok(msg) => tracing::debug!("editor: {msg}"),
                Err(e) => self.state.set_status(format!("save failed: {e}")),
            }
        }
    }

    /// Write the layout a second after it last changed (native, when a layout file is set).
    pub(super) fn persist_layout(&mut self, sys: &mut SystemCtx) {
        let Some(path) = self.state.layout_path.clone() else {
            return;
        };
        if cfg!(target_arch = "wasm32") {
            return;
        }
        let now = sys.resources.get::<Time>().map_or(0.0, |t| t.elapsed.as_secs_f64());
        let json = serde_json::to_string_pretty(&self.state.layout).unwrap_or_default();
        let compact = serde_json::to_string(&self.state.layout).unwrap_or_default();
        if compact == self.state.layout_saved {
            self.state.layout_save_at = None;
            return;
        }
        match self.state.layout_save_at {
            None => self.state.layout_save_at = Some(now + 1.0),
            Some(at) if now >= at => {
                self.state.layout_saved = compact;
                self.state.layout_save_at = None;
                self.state
                    .other_writes
                    .push(path.clone(), write_file(path, json.into_bytes()));
            }
            Some(_) => {}
        }
    }

    pub(super) fn apply_project(&mut self, sys: &mut SystemCtx) {
        let hz = self.state.project.tick_hz;
        let rate = sys.resources.get::<TickRate>().copied().unwrap_or_default();
        if (rate.hz - hz).abs() > 1e-9 {
            let rate = TickRate { hz, ..rate };
            sys.resources.insert(rate);
            if let Some(t) = sys.resources.get_mut::<Time>() {
                t.fixed_delta = rate.step();
            }
        }
    }

    pub(super) fn save_project(&mut self) {
        let path = self.state.project_path.clone();
        match self.state.project.to_ron() {
            Ok(text) => {
                self.state.set_status(format!("saving {path}..."));
                self.state.scene_writes.push("", write_file(path, text.into_bytes()));
            }
            Err(e) => self.state.set_status(format!("project settings: {e}")),
        }
    }

    pub(super) fn reload_project(&mut self) {
        let path = self.state.project_path.clone();
        self.state.project_reads.push(
            "reload",
            read_file_with(path, |path, bytes| {
                let text = String::from_utf8(bytes).map_err(|e| format!("{path}: {e}"))?;
                ProjectSettings::from_ron(&text).map_err(|e| format!("{path}: {e}"))
            }),
        );
    }

    // ----- assets and prefabs -----

    /// Keep the asset browser on the project's asset folder; report background asset work.
    pub(super) fn poll_assets(&mut self, sys: &mut SystemCtx) {
        let dir = std::path::PathBuf::from(&self.state.project.asset_dir);
        if self.state.assets.root() != dir {
            self.state.assets.set_root(dir);
        }
        self.state.assets.poll();
        if let Some(jobs) = sys.resources.get_mut::<AssetJobs>() {
            let messages = jobs.take_messages();
            let spawned = jobs.take_spawned();
            if let Some(m) = messages.last() {
                self.state.set_status(m.clone());
            }
            if self.state.hosted {
                self.state.problems.extend(messages);
            }
            if !spawned.is_empty() {
                self.state.selection.set(spawned);
                self.state.selected = self.state.selection.primary();
            }
        }
    }

    pub(super) fn drop_asset(&mut self, sys: &mut SystemCtx, drag: &AssetDrag, at: Transform, target: Option<Entity>) {
        match drag.kind {
            AssetKind::Scene => {
                self.state.scene_path = crate::prefab::path_string(&drag.path);
                self.open_scene(sys);
            }
            _ => match spawn_asset(sys, self.history, drag, at, target) {
                Ok(spawned) => {
                    if drag.kind == AssetKind::Mesh && !spawned.is_empty() {
                        self.state.selection.set(spawned);
                        self.state.selected = self.state.selection.primary();
                    }
                    let what = match drag.kind {
                        AssetKind::Texture => "texture set",
                        AssetKind::Prefab => "instancing prefab...",
                        _ => "added",
                    };
                    self.state.set_status(format!("{what}: {}", drag.path.display()));
                }
                Err(e) => self.state.set_status(e),
            },
        }
    }

    pub(super) fn asset_actions(&mut self, sys: &mut SystemCtx, actions: Vec<AssetAction>) {
        for a in actions {
            match a {
                AssetAction::OpenScene(path) => {
                    self.state.scene_path = crate::prefab::path_string(&path);
                    self.open_scene(sys);
                }
                AssetAction::Instantiate(path) => {
                    let drag = AssetDrag::from_path(path);
                    self.drop_asset(sys, &drag, Transform::IDENTITY, None);
                }
            }
        }
    }

    pub(super) fn create_prefab(&mut self, sys: &mut SystemCtx, e: Entity) {
        if self.state.hosted {
            self.state.set_status("prefabs cannot be saved in this editor");
            return;
        }
        let dir = std::path::PathBuf::from(&self.state.project.asset_dir);
        match crate::prefab::create_prefab(sys, self.history, e, &dir) {
            Ok(path) => {
                self.state.set_status(format!("prefab {path}"));
                self.state.assets.rescan();
            }
            Err(err) => self.state.set_status(format!("create prefab: {err}")),
        }
    }

    // ----- play mode -----

    /// Play: from edit mode, remember the world first (Stop restores it).
    pub(crate) fn play(&mut self, sys: &mut SystemCtx) {
        self.begin_session(sys);
        if let Some(sim) = sys.resources.get_mut::<SimControl>() {
            sim.play();
        }
        self.state.set_status("playing (Stop restores the scene)");
    }

    fn begin_session(&mut self, sys: &mut SystemCtx) {
        if self.state.play.is_some() {
            return;
        }
        self.history.end_merge();
        let history = self.history.mark();
        if let Some(snapshot) = with_registry(sys, |w, r, _| WorldSnapshot::capture(w, r)) {
            self.state.play = Some(PlaySession { snapshot, history });
        }
    }

    pub(crate) fn pause(&mut self, sys: &mut SystemCtx) {
        if let Some(sim) = sys.resources.get_mut::<SimControl>() {
            sim.pause();
        }
    }

    pub(super) fn toggle_play(&mut self, sys: &mut SystemCtx) {
        let paused = sys.resources.get::<SimControl>().is_none_or(|s| s.is_paused());
        if paused { self.play(sys) } else { self.pause(sys) }
    }

    pub(crate) fn step(&mut self, sys: &mut SystemCtx, n: u64) {
        self.begin_session(sys);
        if let Some(sim) = sys.resources.get_mut::<SimControl>() {
            sim.step(n);
        }
    }

    /// Stop: pause and bring the world back to how it was when Play was pressed. Edits made
    /// while playing are dropped from the undo history.
    pub(crate) fn stop(&mut self, sys: &mut SystemCtx) {
        if let Some(sim) = sys.resources.get_mut::<SimControl>() {
            sim.pause();
        }
        let Some(session) = self.state.play.take() else {
            return;
        };
        with_registry(sys, |w, r, _| session.snapshot.restore(w, r));
        self.history.forget_since(session.history);
        self.state.drop_gone(sys.world);
        self.state.set_status("stopped: scene restored");
    }

    // ----- scene edits -----

    pub(crate) fn add(&mut self, sys: &mut SystemCtx, kind: AddKind, parent: Option<Entity>) {
        let e = scene_ops::add_entity(sys, self.history, kind, parent);
        self.state.select(Some(e));
        self.state.set_status(format!("added {}", kind.label()));
    }

    /// The selection when `e` is part of it, else just `e`.
    fn targets(&self, sys: &SystemCtx, e: Entity) -> Vec<Entity> {
        if self.state.selection.contains(e) {
            selection_roots(sys.world, self.state.selection.as_slice())
        } else {
            vec![e]
        }
    }

    fn delete(&mut self, sys: &mut SystemCtx, targets: Vec<Entity>) {
        if targets.is_empty() {
            return;
        }
        scene_ops::delete_entities(sys, self.history, &targets);
        let n = targets.len();
        self.state.drop_gone(sys.world);
        self.state.set_status(if n > 1 {
            format!("deleted {n}")
        } else {
            "deleted".into()
        });
    }

    fn duplicate(&mut self, sys: &mut SystemCtx, targets: Vec<Entity>) {
        let copies = scene_ops::duplicate_entities(sys, self.history, &targets);
        if copies.is_empty() {
            return;
        }
        self.state.select_all(copies);
        self.state.set_status("duplicated");
    }

    pub(crate) fn delete_selected(&mut self, sys: &mut SystemCtx) {
        let targets = selection_roots(sys.world, self.state.selection.as_slice());
        self.delete(sys, targets);
    }

    pub(crate) fn duplicate_selected(&mut self, sys: &mut SystemCtx) {
        let targets = selection_roots(sys.world, self.state.selection.as_slice());
        self.duplicate(sys, targets);
    }

    fn reparent(&mut self, sys: &mut SystemCtx, child: Entity, parent: Option<Entity>) -> bool {
        if !crate::hierarchy::can_reparent(sys.world, child, parent) {
            return false;
        }
        let Some(id) = ensure_stable_id(sys.world, child) else {
            return false;
        };
        let before = sys
            .world
            .get::<&Parent>(child)
            .ok()
            .map(|p| p.0)
            .and_then(|p| ensure_stable_id(sys.world, p));
        let after = parent.and_then(|p| ensure_stable_id(sys.world, p));
        if before == after {
            return false;
        }
        let history = &mut *self.history;
        with_registry(sys, |w, r, _| {
            history.execute(EditCommand::reparent(id, before, after), w, r)
        });
        true
    }

    fn rename(&mut self, sys: &mut SystemCtx, e: Entity, text: String) {
        let Some(id) = ensure_stable_id(sys.world, e) else {
            return;
        };
        let before = sys.world.get::<&Name>(e).ok().map(|n| Name(n.0.clone()));
        let after = (!text.is_empty()).then_some(Name(text));
        if before.as_ref().map(|n| &n.0) == after.as_ref().map(|n| &n.0) {
            return;
        }
        let history = &mut *self.history;
        with_registry(sys, |w, r, _| {
            history.execute(EditCommand::set("Rename", id, before, after), w, r)
        });
        self.state.set_status("renamed");
    }

    pub(super) fn apply_hierarchy(&mut self, sys: &mut SystemCtx, action: HierarchyAction) {
        match action {
            HierarchyAction::Select(e) => self.state.select(Some(e)),
            HierarchyAction::ToggleSelect(e) => {
                self.state.selection.toggle(e);
                self.state.selected = self.state.selection.primary();
            }
            HierarchyAction::SelectMany(list) => {
                self.state.selection.set(list);
                self.state.selected = self.state.selection.primary();
            }
            HierarchyAction::Rename(e, text) => self.rename(sys, e, text),
            HierarchyAction::Delete(e) => {
                let targets = self.targets(sys, e);
                self.delete(sys, targets);
            }
            HierarchyAction::Duplicate(e) => {
                let targets = self.targets(sys, e);
                self.duplicate(sys, targets);
            }
            HierarchyAction::Add(kind, parent) => self.add(sys, kind, parent),
            HierarchyAction::CreatePrefab(e) => self.create_prefab(sys, e),
            HierarchyAction::DropAsset(drag, target) => {
                // Under an entity: at its origin (local identity); else at the world origin.
                self.drop_asset(sys, &drag, Transform::IDENTITY, target);
            }
            HierarchyAction::Reparent { child, parent } => {
                let targets = self.targets(sys, child);
                let start = self.history.undo_len();
                let moved = targets
                    .into_iter()
                    .filter(|&c| Some(c) != parent)
                    .filter(|&c| self.reparent(sys, c, parent))
                    .count();
                if moved > 1 {
                    self.history.squash_since(start, format!("Reparent {moved} entities"));
                }
                if moved > 0 {
                    self.state.set_status("reparented");
                }
            }
        }
    }

    /// Texture editor "use on selection": set the image as the selected entity's material
    /// texture (undoable). The uploaded texture is re-used while the image is unchanged.
    pub(super) fn texture_to_selection(&mut self, sys: &mut SystemCtx) {
        self.tex.apply_to_selection = false;
        let (Some(e), true) = (self.state.selected, self.tex.image().is_some()) else {
            self.state.set_status("select an entity with a material first");
            return;
        };
        let Some(id) = ensure_stable_id(sys.world, e) else {
            return;
        };
        let Some(assets) = sys.resources.get_mut::<RenderAssets>() else {
            return;
        };
        let revision = self.tex.revision();
        let handle = match self.state.applied_texture {
            Some((rev, handle)) if rev == revision && self.state.owned_textures.contains(&handle) => handle,
            _ => {
                let Some(img) = self.tex.image().cloned() else { return };
                let handle = assets.add_image(img);
                self.state.owned_textures.push(handle);
                self.state.applied_texture = Some((revision, handle));
                handle
            }
        };
        let before = sys.world.get::<&Material>(e).ok().map(|m| (*m).clone());
        let mut after = before.clone().unwrap_or_default();
        after.base_color_texture = Some(handle);
        let _ = sys.world.insert_one(e, after.clone());
        self.history
            .push(EditCommand::set("Set texture", id, before, Some(after)));
        self.state.set_status("texture applied to selection");
    }

    /// Model editor "add to scene" (undoable).
    pub(super) fn model_to_scene(&mut self, sys: &mut SystemCtx) {
        self.model.add_to_scene = false;
        let mesh = self.model.mesh().clone();
        let color = self.model.color;
        let Some(assets) = sys.resources.get_mut::<RenderAssets>() else {
            return;
        };
        let handle = assets.add_mesh(mesh.clone());
        let e = sys.world.spawn((
            Name("Model".into()),
            Transform::IDENTITY,
            MeshSource::Data(mesh),
            Mesh3d(handle),
            Material::color(color.into()),
        ));
        scene_ops::record_spawn(sys, self.history, "Add model", &[e]);
        self.state.select(Some(e));
        self.state.set_status("model added to scene");
    }
}

/// Read a scene file in the background.
fn read_scene(path: String) -> Task<Result<SceneFile, String>> {
    read_file_with(path, |path, bytes| {
        Ok(SceneFile::parse(bytes, SceneFormat::from_path(path)))
    })
}

/// The first of them for the status, which is one line, and the others in the console.
fn in_a_line(told: &[String]) -> String {
    let Some((first, others)) = told.split_first() else {
        return String::new();
    };
    for other in others {
        tracing::warn!("editor: {other}");
    }
    match others.len() {
        0 => first.clone(),
        n => format!("{first} · and {n} more, see the console"),
    }
}
