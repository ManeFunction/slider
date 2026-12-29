//! The app's entries in the macOS menu bar, so panels open and close with the
//! mouse alone: Open in the app menu, undo and redo in "Edit", full screen in
//! "Window", the rest in the "Show" menu. Other systems have no menu bar to put them in.

/// What the entries do, in the order the menus list them.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum MenuCommand {
    Folders,
    Move,
    MoveEditor,
    PhotoNumber,
    PhotoPath,
    Fullscreen,
    Undo,
    Redo,
}

#[cfg(target_os = "macos")]
use objc2_app_kit::NSEventModifierFlags;

#[cfg(target_os = "macos")]
impl MenuCommand {
    pub const ALL: [MenuCommand; 8] = [
        MenuCommand::Folders,
        MenuCommand::Move,
        MenuCommand::MoveEditor,
        MenuCommand::PhotoNumber,
        MenuCommand::PhotoPath,
        MenuCommand::Fullscreen,
        MenuCommand::Undo,
        MenuCommand::Redo,
    ];

    /// The title with its hotkey letter in brackets, which shows underlined.
    fn title(self) -> &'static str {
        match self {
            MenuCommand::Folders => "[O]pen",
            MenuCommand::Move => "[M]ove Menu",
            MenuCommand::MoveEditor => "Edit Move Folders",
            MenuCommand::PhotoNumber => "Photo [N]umber",
            MenuCommand::PhotoPath => "Photo [P]ath",
            MenuCommand::Fullscreen => "[F]ullscreen",
            MenuCommand::Undo => "Undo",
            MenuCommand::Redo => "Redo",
        }
    }

    /// The letter and its modifiers, for a key the title can't show. It
    /// stands on the right side of the entry.
    fn key(self) -> Option<(&'static str, NSEventModifierFlags)> {
        use NSEventModifierFlags as Mods;
        match self {
            MenuCommand::MoveEditor => Some(("m", Mods::Shift)),
            MenuCommand::Undo => Some(("z", Mods::Command)),
            MenuCommand::Redo => Some(("z", Mods::Command | Mods::Shift)),
            _ => None,
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::MenuBar;

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{
        AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
    };
    use objc2_app_kit::{
        NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSFont, NSFontAttributeName,
        NSMenu, NSMenuDelegate, NSMenuItem, NSUnderlineStyleAttributeName,
    };
    use objc2_foundation::{
        NSMutableAttributedString, NSNumber, NSObject, NSObjectProtocol, NSRange, NSString,
        ns_string,
    };
    use winit::event_loop::EventLoopProxy;

    use super::MenuCommand;
    use crate::app::UserEvent;
    use crate::menu::Label;

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and there is no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = EventLoopProxy<UserEvent>]
        struct Target;

        impl Target {
            #[unsafe(method(pick:))]
            fn pick(&self, item: &NSMenuItem) {
                if let Some(command) = MenuCommand::ALL.get(item.tag() as usize) {
                    let _ = self.ivars().send_event(UserEvent::Menu(*command));
                }
            }
        }

        unsafe impl NSObjectProtocol for Target {}
        unsafe impl NSMenuDelegate for Target {
            #[unsafe(method(menuWillOpen:))]
            fn will_open(&self, menu: &NSMenu) {
                show_keys(menu, true);
            }

            #[unsafe(method(menuDidClose:))]
            fn did_close(&self, menu: &NSMenu) {
                show_keys(menu, false);
            }
        }
    );

    /// Entries have their keys only while the menu is open, to show them. The
    /// window handles the keys: with the menu closed, AppKit would take them
    /// from the name field while the user types there.
    fn show_keys(menu: &NSMenu, on: bool) {
        for (i, command) in MenuCommand::ALL.into_iter().enumerate() {
            if let Some((key, _)) = command.key()
                && let Some(item) = menu.itemWithTag(i as isize)
            {
                item.setKeyEquivalent(&NSString::from_str(if on { key } else { "" }));
            }
        }
    }

    pub struct MenuBar {
        /// In the order of `MenuCommand::ALL`.
        items: Vec<Retained<NSMenuItem>>,
        /// Menus and their items hold their target weakly, so it's kept here.
        _target: Retained<Target>,
        checked: [bool; MenuCommand::ALL.len()],
    }

    impl MenuBar {
        /// Adds the entries to the bar winit made. `None` when there is no bar.
        pub fn install(proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
            let mtm = MainThreadMarker::new()?;
            let bar = NSApplication::sharedApplication(mtm).mainMenu()?;
            let app_menu = bar.itemAtIndex(0)?.submenu()?;
            let target = Target::alloc(mtm).set_ivars(proxy);
            // SAFETY: NSObject's `init` has this signature.
            let target: Retained<Target> = unsafe { msg_send![super(target), init] };
            let edit = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Edit"));
            edit.setDelegate(Some(ProtocolObject::from_ref(&*target)));

            let show = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Show"));
            show.setDelegate(Some(ProtocolObject::from_ref(&*target)));

            let window = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Window"));

            let mut items = Vec::new();
            for (i, command) in MenuCommand::ALL.into_iter().enumerate() {
                let item = entry(mtm, command, &target);
                item.setTag(i as isize);
                match command {
                    MenuCommand::Folders => {
                        // At the top, above About.
                        app_menu.insertItem_atIndex(&item, 0);
                        app_menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), 1);
                    }
                    MenuCommand::PhotoNumber => {
                        show.addItem(&NSMenuItem::separatorItem(mtm));
                        show.addItem(&item);
                    }
                    MenuCommand::Fullscreen => window.addItem(&item),
                    MenuCommand::Undo | MenuCommand::Redo => edit.addItem(&item),
                    _ => show.addItem(&item),
                }
                items.push(item);
            }
            for menu in [&edit, &show, &window] {
                let holder = NSMenuItem::new(mtm);
                holder.setSubmenu(Some(menu));
                bar.addItem(&holder);
            }
            Some(Self {
                items,
                _target: target,
                checked: [false; MenuCommand::ALL.len()],
            })
        }

        /// Puts checkmarks on what shows now, in the order of `MenuCommand::ALL`.
        pub fn show_checked(&mut self, checked: [bool; MenuCommand::ALL.len()]) {
            if self.checked == checked {
                return;
            }
            self.checked = checked;
            for (item, on) in self.items.iter().zip(checked) {
                item.setState(if on {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
            }
        }

        /// Picks an entry as a click does (for the self-test).
        pub fn pick(&self, index: usize) {
            // SAFETY: `menu` is only read, on the main thread.
            if let Some(item) = self.items.get(index)
                && let Some(menu) = unsafe { item.menu() }
            {
                menu.performActionForItemAtIndex(menu.indexOfItem(item));
            }
        }
    }

    fn entry(mtm: MainThreadMarker, command: MenuCommand, target: &Target) -> Retained<NSMenuItem> {
        let label = Label::parse(command.title());
        let title = NSString::from_str(&label.text);
        // SAFETY: the target has `pick:`, which takes the item.
        let item = unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &title,
                Some(sel!(pick:)),
                ns_string!(""),
            );
            item.setTarget(Some(target));
            item
        };
        if let Some((_, mods)) = command.key() {
            item.setKeyEquivalentModifierMask(mods);
        }
        if let Some(at) = label.underline {
            let styled = NSMutableAttributedString::initWithString(
                NSMutableAttributedString::alloc(),
                &title,
            );
            // SAFETY: the attributes have the types AppKit wants, and the
            // titles are ASCII, so the ranges are within the text.
            unsafe {
                styled.addAttribute_value_range(
                    NSFontAttributeName,
                    &NSFont::menuFontOfSize(0.0),
                    NSRange::new(0, title.length()),
                );
                styled.addAttribute_value_range(
                    NSUnderlineStyleAttributeName,
                    &NSNumber::new_isize(1), // NSUnderlineStyleSingle
                    NSRange::new(at, 1),
                );
            }
            item.setAttributedTitle(Some(&styled));
        }
        item
    }
}
