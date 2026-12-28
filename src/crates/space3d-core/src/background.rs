//! What must happen at once when the app goes to the background or comes back.
//!
//! On a phone no frame runs between the two (the platform runner stops them with the
//! surface), so a system that reads an event would hear of the suspension only after the
//! resume. A hook runs inside the platform's own callback instead.

use crate::{Resources, SystemCtx, World};

type Hook = Box<dyn Fn(&mut Resources, bool) + Send + Sync>;
type System = Box<dyn Fn(&mut SystemCtx, bool) + Send + Sync>;

/// The hooks (resource). A plugin adds one with [`BackgroundHooks::add`], or with
/// [`BackgroundHooks::add_system`] when it needs the world too; the platform runner calls
/// [`BackgroundHooks::run_all`] with `true` when the app is suspended and `false` when it is
/// resumed (also at the first start).
#[derive(Default)]
pub struct BackgroundHooks {
    hooks: Vec<Hook>,
    systems: Vec<System>,
}

impl BackgroundHooks {
    /// Add a hook: `hook(resources, in_background)`.
    pub fn add(&mut self, hook: impl Fn(&mut Resources, bool) + Send + Sync + 'static) {
        self.hooks.push(Box::new(hook));
    }

    /// Add a hook that gets the world too: `system(ctx, in_background)`, for what runs a game's
    /// own code. [`Self::run_all`] runs these while the engine is still awake: before the hooks
    /// of [`Self::add`] on the way out (sound still plays), after them on the way back.
    pub fn add_system(&mut self, system: impl Fn(&mut SystemCtx, bool) + Send + Sync + 'static) {
        self.systems.push(Box::new(system));
    }

    /// Run every hook of [`Self::add`], in the order they were added. A hook added by a hook is
    /// kept for the next time.
    pub fn run(resources: &mut Resources, in_background: bool) {
        let Some(hooks) = resources.remove::<Self>() else {
            return;
        };
        for hook in &hooks.hooks {
            hook(resources, in_background);
        }
        let added = resources.insert(hooks);
        if let Some(mut added) = added {
            let hooks = resources.init::<Self>();
            hooks.hooks.append(&mut added.hooks);
            hooks.systems.append(&mut added.systems);
        }
    }

    /// [`Self::run`], and the systems of [`Self::add_system`]: what the platform runner calls.
    pub fn run_all(world: &mut World, resources: &mut Resources, in_background: bool) {
        if !in_background {
            Self::run(resources, false);
        }
        // Out of the resources while they run, so that they have all of them.
        if let Some(systems) = resources
            .get_mut::<Self>()
            .map(|hooks| std::mem::take(&mut hooks.systems))
        {
            let mut ctx = SystemCtx {
                world: &mut *world,
                resources: &mut *resources,
            };
            for system in &systems {
                system(&mut ctx, in_background);
            }
            let hooks = ctx.resources.init::<Self>();
            let added = std::mem::replace(&mut hooks.systems, systems);
            hooks.systems.extend(added);
        }
        if in_background {
            Self::run(resources, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_run_in_order_with_the_resources() {
        let mut resources = Resources::default();
        resources.insert(Vec::<(u8, bool)>::new());
        let hooks = resources.init::<BackgroundHooks>();
        hooks.add(|r, bg| r.expect_mut::<Vec<(u8, bool)>>().push((1, bg)));
        hooks.add(|r, bg| {
            r.expect_mut::<Vec<(u8, bool)>>().push((2, bg));
            // A hook may add a hook; it runs from the next time on.
            if bg {
                r.init::<BackgroundHooks>()
                    .add(|r, bg| r.expect_mut::<Vec<(u8, bool)>>().push((3, bg)));
            }
        });
        BackgroundHooks::run(&mut resources, true);
        BackgroundHooks::run(&mut resources, false);
        assert_eq!(
            resources.expect::<Vec<(u8, bool)>>(),
            &vec![(1, true), (2, true), (1, false), (2, false), (3, false)]
        );
        // No hooks at all: nothing happens.
        BackgroundHooks::run(&mut Resources::default(), true);
    }
}
