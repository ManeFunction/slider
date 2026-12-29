//! The "Panels" menu in the macOS menu bar, so every panel opens and closes
//! with the mouse alone. Other systems have no menu bar to put it in.

/// The panels, in the order the menu lists them.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum PanelKind {
    Folders,
    Move,
    MoveEditor,
}

#[cfg(target_os = "macos")]
pub use macos::MenuBar;

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{
        NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem,
    };
    use objc2_foundation::{NSObject, NSString, ns_string};
    use winit::event_loop::EventLoopProxy;

    use super::PanelKind;
    use crate::app::UserEvent;

    /// The keys stand in the titles: as real key equivalents they would be
    /// taken from the name field while the user types there.
    const ITEMS: [(PanelKind, &str); 3] = [
        (PanelKind::Folders, "Folders (O)"),
        (PanelKind::Move, "Move Menu (M)"),
        (PanelKind::MoveEditor, "Edit Move Folders (⇧M)"),
    ];

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and there is no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = EventLoopProxy<UserEvent>]
        struct Target;

        impl Target {
            #[unsafe(method(pickPanel:))]
            fn pick_panel(&self, item: &NSMenuItem) {
                if let Some((kind, _)) = ITEMS.get(item.tag() as usize) {
                    let _ = self.ivars().send_event(UserEvent::TogglePanel(*kind));
                }
            }
        }
    );

    pub struct MenuBar {
        menu: Retained<NSMenu>,
        items: Vec<Retained<NSMenuItem>>,
        /// Menu items hold their target weakly, so it's kept here.
        _target: Retained<Target>,
        open: Option<PanelKind>,
    }

    impl MenuBar {
        /// Adds the menu to the bar winit made. `None` when there is no bar.
        pub fn install(proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
            let mtm = MainThreadMarker::new()?;
            let bar = NSApplication::sharedApplication(mtm).mainMenu()?;
            let target = Target::alloc(mtm).set_ivars(proxy);
            // SAFETY: NSObject's `init` has this signature.
            let target: Retained<Target> = unsafe { msg_send![super(target), init] };
            let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Panels"));
            let items = ITEMS
                .iter()
                .enumerate()
                .map(|(i, (_, title))| {
                    // SAFETY: the target has `pickPanel:`, which takes the item.
                    let item = unsafe {
                        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                            NSMenuItem::alloc(mtm),
                            &NSString::from_str(title),
                            Some(sel!(pickPanel:)),
                            ns_string!(""),
                        );
                        item.setTarget(Some(&target));
                        item
                    };
                    item.setTag(i as isize);
                    menu.addItem(&item);
                    item
                })
                .collect();
            let holder = NSMenuItem::new(mtm);
            holder.setSubmenu(Some(&menu));
            bar.addItem(&holder);
            Some(Self {
                menu,
                items,
                _target: target,
                open: None,
            })
        }

        /// Puts the checkmark on the open panel.
        pub fn show_open(&mut self, open: Option<PanelKind>) {
            if self.open == open {
                return;
            }
            self.open = open;
            for (item, (kind, _)) in self.items.iter().zip(ITEMS) {
                item.setState(if Some(kind) == open {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
            }
        }

        /// Picks the entry at `index` as a click does (for the self-test).
        pub fn pick(&self, index: usize) {
            if index < self.items.len() {
                self.menu.performActionForItemAtIndex(index as isize);
            }
        }
    }
}
