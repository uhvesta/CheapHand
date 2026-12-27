//! The window: the sessions at the left, the conversation with the message box under it, and what
//! is kept about the session at the right.

mod aim;
mod archive;
mod bars;
mod below;
mod beside;
mod breaks;
mod copying;
mod cut;
mod editor;
mod entries;
mod heads;
mod inbox;
mod intents;
mod kinds;
mod line;
mod machines;
mod opened;
mod pair;
mod palette;
mod panel;
mod parts;
mod pasting;
mod reach;
mod review;
mod room;
mod sessions;
mod settings;
mod side;
mod talk;
mod terminal;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use cheaphand_view::{Body, Chat, Entry, Form, Menu};
use gpui::base::input::{InputEvent, InputState, Paste, SelectAll, TextareaState};
use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Entity, FocusHandle, Focusable, KeyBinding, KeyDownEvent,
    MouseUpEvent, PathPromptOptions, ScrollHandle, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, WindowAppearance, actions, div, svg,
};
use tca::LocalStore;
use tokio::runtime::Handle;
use tokio::sync::Notify;

use self::room::Drawer;
use self::talk::Pane;
use crate::aside::Purpose;
use crate::beside::What;
use crate::desk::{Action, Desk, Desking, Do, SettingsPage};
use crate::look::{Look, SANS, next_size, px, unzoomed, zoom_to};
use crate::marks::Marks;
use crate::pair::Pairing;
use crate::tree::{At, Row};
use crate::world::World;

/// What the message box says while it is empty and nothing is asked.
const MESSAGE: &str = "Ask for something, or / for commands";

actions!(
    cheaphand,
    [
        Send,
        SendBeside,
        CloseBeside,
        AgentBefore,
        AgentAfter,
        Agents,
        SendLater,
        SendNow,
        NewLine,
        Complete,
        Less,
        More,
        MarkUnread,
        StopOne,
        Up,
        Down,
        PageUp,
        PageDown,
        ToBegin,
        ToEnd,
        Escape,
        Next,
        Before,
        NextMode,
        NextPermissions,
        NewSession,
        OpenFolder,
        ToggleSessions,
        TogglePanel,
        GoTo,
        ToTree,
        Larger,
        Smaller,
        OpenArchive,
        ToggleTerminal,
        TogglePair,
        SendNotes,
        AllChanges,
        Settings,
        Find,
        Models,
        Earlier,
        NextSession,
        LastSession,
        NextLine,
        LineBefore,
        WayBack,
        ToBackground,
        ToDefinition,
        PeekAtDefinition,
        BackFromDefinition,
        CloseWindow,
        Quit,
    ]
);

/// A key pressed along with Cmd on a Mac, and with Ctrl elsewhere.
macro_rules! with {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// Binds the keys. Later ones win over those of the text boxes.
pub fn bind_keys(cx: &mut App) {
    crate::parts::init(cx);
    const TALK: Option<&str> = Some("Composer > Input");
    const PICK: Option<&str> = Some("Picker");
    const ASK: Option<&str> = Some("Palette > Input");
    const SHELL: Option<&str> = Some("Shell");
    cx.bind_keys([
        KeyBinding::new("enter", Send, TALK),
        KeyBinding::new("enter", SendBeside, Some("Beside > Input")),
        KeyBinding::new("escape", CloseBeside, Some("Beside > Input")),
        KeyBinding::new("up", Up, Some("Beside > Input")),
        KeyBinding::new("left", Less, Some("Beside > Input")),
        KeyBinding::new("right", More, Some("Beside > Input")),
        KeyBinding::new("down", Down, Some("Beside > Input")),
        KeyBinding::new(with!("["), AgentBefore, Some("Beside > Input")),
        KeyBinding::new(with!("]"), AgentAfter, Some("Beside > Input")),
        KeyBinding::new(with!("["), AgentBefore, SHELL),
        KeyBinding::new(with!("]"), AgentAfter, SHELL),
        KeyBinding::new(with!("shift-a"), Agents, SHELL),
        KeyBinding::new(with!("enter"), SendLater, TALK),
        KeyBinding::new("alt-m", SendNow, TALK),
        KeyBinding::new("alt-m", SendNow, Some("Beside > Input")),
        KeyBinding::new("shift-enter", NewLine, TALK),
        KeyBinding::new("alt-enter", NewLine, TALK),
        KeyBinding::new("tab", Complete, TALK),
        KeyBinding::new("shift-tab", NextMode, TALK),
        KeyBinding::new("up", Up, TALK),
        KeyBinding::new("down", Down, TALK),
        KeyBinding::new("left", Less, TALK),
        KeyBinding::new("right", More, TALK),
        KeyBinding::new("escape", Escape, TALK),
        KeyBinding::new("pageup", PageUp, TALK),
        KeyBinding::new("pagedown", PageDown, TALK),
        KeyBinding::new(with!("home"), ToBegin, TALK),
        KeyBinding::new(with!("end"), ToEnd, TALK),
        KeyBinding::new("pageup", PageUp, Some("Beside > Input")),
        KeyBinding::new("pagedown", PageDown, Some("Beside > Input")),
        KeyBinding::new(with!("home"), ToBegin, Some("Beside > Input")),
        KeyBinding::new(with!("end"), ToEnd, Some("Beside > Input")),
        KeyBinding::new("pageup", PageUp, SHELL),
        KeyBinding::new("pagedown", PageDown, SHELL),
        KeyBinding::new(with!("home"), ToBegin, SHELL),
        KeyBinding::new(with!("end"), ToEnd, SHELL),
        KeyBinding::new("enter", Send, Some("Tree > Input")),
        KeyBinding::new("down", Down, Some("Tree > Input")),
        KeyBinding::new("enter", Send, PICK),
        KeyBinding::new("up", Up, PICK),
        KeyBinding::new("down", Down, PICK),
        KeyBinding::new("escape", Escape, PICK),
        KeyBinding::new("enter", Send, Some("Picker > Input")),
        KeyBinding::new("x", StopOne, Some("AtWork")),
        KeyBinding::new("up", Up, Some("Picker > Input")),
        KeyBinding::new("down", Down, Some("Picker > Input")),
        KeyBinding::new("escape", Escape, Some("Picker > Input")),
        KeyBinding::new("left", Less, PICK),
        KeyBinding::new("right", More, PICK),
        KeyBinding::new("tab", Complete, PICK),
        KeyBinding::new("left", Less, Some("Picker > Input")),
        KeyBinding::new("right", More, Some("Picker > Input")),
        KeyBinding::new("tab", Complete, Some("Picker > Input")),
        KeyBinding::new(with!("shift-u"), MarkUnread, SHELL),
        KeyBinding::new("escape", Escape, SHELL),
        KeyBinding::new(with!("a"), SelectAll, SHELL),
        KeyBinding::new(with!("v"), Paste, SHELL),
        KeyBinding::new(with!("v"), gpui::NoAction {}, Some("Terminal")),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-a", gpui::NoAction {}, Some("Terminal")),
        KeyBinding::new("escape", Escape, Some("Setting > Input")),
        KeyBinding::new("tab", Next, SHELL),
        KeyBinding::new("shift-tab", Before, SHELL),
        KeyBinding::new("tab", Next, Some("Beside > Input")),
        KeyBinding::new("shift-tab", Before, Some("Beside > Input")),
        KeyBinding::new("escape", CloseBeside, Some("Intent > Input")),
        // There it takes an intent out from under its own.
        KeyBinding::new("alt-left", gpui::NoAction {}, Some("Tree")),
        KeyBinding::new("escape", Escape, Some("Aim > Input")),
        KeyBinding::new("tab", Next, Some("Aim > Input")),
        KeyBinding::new("shift-tab", Before, Some("Aim > Input")),
        KeyBinding::new("escape", Escape, Some("Inbox > Input")),
        KeyBinding::new("tab", Next, Some("Inbox > Input")),
        KeyBinding::new("shift-tab", Before, Some("Inbox > Input")),
        KeyBinding::new("enter", inbox::SayIt, Some("Reply > Input")),
        KeyBinding::new("shift-enter", inbox::LineThere, Some("Reply > Input")),
        KeyBinding::new("tab", Down, ASK),
        KeyBinding::new("shift-tab", Up, ASK),
        KeyBinding::new("up", Up, Some("Block")),
        KeyBinding::new("down", Down, Some("Block")),
        KeyBinding::new(with!("n"), NewSession, SHELL),
        KeyBinding::new(with!("o"), OpenFolder, SHELL),
        KeyBinding::new(with!("b"), ToggleSessions, SHELL),
        KeyBinding::new(with!("0"), ToTree, SHELL),
        // As it is on the key, and as it is with Shift held.
        KeyBinding::new(with!("="), Larger, None),
        KeyBinding::new(with!("+"), Larger, None),
        KeyBinding::new(with!("shift-="), Larger, None),
        KeyBinding::new(with!("-"), Smaller, None),
        KeyBinding::new(with!("shift-x"), OpenArchive, SHELL),
        KeyBinding::new(with!("k"), GoTo, SHELL),
        KeyBinding::new(with!("shift-i"), TogglePanel, SHELL),
        KeyBinding::new("ctrl-`", ToggleTerminal, SHELL),
        KeyBinding::new("ctrl-`", ToggleTerminal, Some("Terminal")),
        KeyBinding::new(with!("shift-e"), TogglePair, SHELL),
        KeyBinding::new(with!("shift-enter"), SendNotes, SHELL),
        KeyBinding::new(with!("shift-r"), AllChanges, SHELL),
        KeyBinding::new("enter", Send, ASK),
        KeyBinding::new("up", Up, ASK),
        KeyBinding::new("down", Down, ASK),
        KeyBinding::new("escape", Escape, ASK),
        KeyBinding::new(with!(","), Settings, SHELL),
        KeyBinding::new(with!("f"), Find, SHELL),
        KeyBinding::new(with!("f"), Find, TALK),
        KeyBinding::new(with!("r"), Earlier, SHELL),
        KeyBinding::new(with!("shift-m"), Models, SHELL),
        KeyBinding::new(with!("shift-p"), NextPermissions, SHELL),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("alt-p", Models, SHELL),
        KeyBinding::new(with!("shift-b"), ToBackground, SHELL),
        KeyBinding::new(with!("alt-down"), NextLine, SHELL),
        KeyBinding::new(with!("alt-up"), LineBefore, SHELL),
        KeyBinding::new(with!("alt-left"), WayBack, SHELL),
        KeyBinding::new("ctrl-tab", NextSession, SHELL),
        KeyBinding::new("ctrl-shift-tab", LastSession, SHELL),
        KeyBinding::new("f12", ToDefinition, SHELL),
        KeyBinding::new("alt-f12", PeekAtDefinition, SHELL),
        KeyBinding::new("alt-left", BackFromDefinition, SHELL),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl--", BackFromDefinition, SHELL),
        KeyBinding::new(with!("w"), CloseWindow, SHELL),
        KeyBinding::new(with!("q"), Quit, None),
    ]);
    // What runs in a terminal has its own use for these, whatever they do elsewhere: Ctrl-W takes a
    // word away there, and Escape is half of vim.
    #[rustfmt::skip]
    let theirs = [
        "escape", "tab", "shift-tab", "alt-left", "alt-p", "f12", "alt-f12", "ctrl--",
        "ctrl-,", "ctrl-0", "ctrl-[", "ctrl-]", "ctrl-b", "ctrl-f", "ctrl-k", "ctrl-n", "ctrl-o",
        "ctrl-q", "ctrl-r", "ctrl-w",
    ];
    cx.bind_keys(theirs.map(|k| KeyBinding::new(k, gpui::NoAction {}, Some("Terminal"))));
    // A text box has a use of its own for some of these, and they are the window's there as well.
    for at in [
        TALK,
        Some("Beside > Input"),
        Some("Intent > Input"),
        Some("Tree > Input"),
        Some("Aim > Input"),
        Some("Inbox > Input"),
    ] {
        cx.bind_keys([
            KeyBinding::new(with!("shift-a"), Agents, at),
            KeyBinding::new(with!("shift-u"), MarkUnread, at),
            KeyBinding::new(with!("b"), ToggleSessions, at),
            KeyBinding::new(with!("0"), ToTree, at),
            KeyBinding::new(with!("shift-x"), OpenArchive, at),
            KeyBinding::new(with!("k"), GoTo, at),
            KeyBinding::new(with!("shift-i"), TogglePanel, at),
            KeyBinding::new("ctrl-`", ToggleTerminal, at),
            KeyBinding::new(with!("shift-e"), TogglePair, at),
            KeyBinding::new(with!("shift-r"), AllChanges, at),
            KeyBinding::new(with!("alt-down"), NextLine, at),
            KeyBinding::new(with!("alt-up"), LineBefore, at),
            KeyBinding::new(with!("alt-left"), WayBack, at),
        ]);
    }
}

pub struct Shell {
    store: LocalStore<Desking>,
    pub(crate) look: Look,
    /// The settings the look was made of, and whether the system is dark.
    looked: (String, bool, bool),
    message: Entity<TextareaState>,
    /// What is looked for in a list, and among the sessions.
    seek: Entity<InputState>,
    search: Entity<InputState>,
    seek_archive: Entity<InputState>,
    seek_settings: Entity<InputState>,
    /// A setting that is being written, and which one that is.
    setting_box: Entity<InputState>,
    /// The prompt of a kind of chat, and which was put in there last.
    kind_box: Entity<TextareaState>,
    kind_was: Option<(String, String)>,
    sets: Option<(String, String)>,
    /// What `ssh` asks for, and the question that it is for.
    secret: Entity<InputState>,
    ssh_asks: u64,
    ssh_box: FocusHandle,
    /// What is typed into the box over the window, and what that was for.
    ask: Entity<InputState>,
    asked: Option<Purpose>,
    focus: FocusHandle,
    picker: FocusHandle,
    /// What the message box says while it is empty.
    box_is_for: String,
    words_are_for: String,
    list: UniformListScrollHandle,
    /// The choices of a question, in the conversation and beside it, and which was chosen there.
    offers: [(ScrollHandle, Cell<usize>); 2],
    /// The list that was in view when everything was last put in step.
    menu: Option<(String, bool)>,
    /// It belongs to the pane beside the conversation.
    menu_beside: bool,
    /// Which draft the message box was last filled with.
    filled: (u64, u64),
    /// What was put into a part of the message box last, and into the one beside.
    put: [(u64, u64); 2],
    /// The rows of the pasted texts that are open over the two.
    peeks: [pasting::Peek; 2],
    titled: String,
    panes: HashMap<u64, Pane>,
    /// The pane that is scrolled by a page or more, its list, and how far it has to go yet.
    paging: Option<(u64, gpui::ListState, gpui::Pixels)>,
    rows: Rc<Vec<Row>>,
    rows_of: u64,
    /// The order that the sessions had when the mouse came over them, which they keep while it is
    /// there: a line that moves away under the hand is hit by mistake.
    held: Vec<At>,
    side_list: UniformListScrollHandle,
    away_list: UniformListScrollHandle,
    /// The keys are on the tree, and at which session.
    tree: gpui::FocusHandle,
    tree_at: Option<At>,
    /// A session is dragged, and there are machines that it can go to.
    drags: Rc<Cell<bool>>,
    /// Which line that was when it was there last.
    tree_was: Option<usize>,
    /// Whether that line is marked.
    tree_shows: bool,
    /// The sub-agent that is open beside the conversation.
    agent: Option<String>,
    /// What is drawn right now belongs to the conversation beside the main one.
    at_beside: bool,
    /// And that one is the side chat.
    at_side: bool,
    /// Sub-agents that wait for their user.
    asking: Vec<String>,
    /// The question of the conversation, and that of the one beside.
    asking_at: [below::Asking; 2],
    /// How high the part with the conversation is.
    high: f32,
    /// What is marked of the text that isn't in a box, and whether the mouse is held where that
    /// scrolls.
    pub(crate) marks: Marks,
    scrolls: bool,
    /// What the last click folded, from inside it.
    folded: Option<heads::Folded>,
    /// What the block that is drawn right now has the keys by.
    drawn: RefCell<Option<FocusHandle>>,
    /// The colors of the code that shows, kept until it or they change.
    colored: entries::Colored,
    /// The keys came to where they are by Tab.
    by_tab: bool,
    /// Until when Enter is still down from the press before, unless it is let go of.
    enter: u64,
    /// How far the wheel turned over the box over the window, short of a line.
    wheel: f32,
    /// What lies over the conversation for want of room, and what was in view with it.
    drawer: Option<Drawer>,
    drawn_at: (u64, bool, Option<bool>),
    /// The message box isn't drawn, and the keys are to go there once it is.
    hidden: bool,
    to_message: bool,
    /// What is written there, the intent, and which ones the boxes were last filled with.
    words: Entity<TextareaState>,
    intent: Entity<TextareaState>,
    beside: (u64, u64),
    code_list: UniformListScrollHandle,
    pair_moved: u64,
    terminal: terminal::Held,
    /// The box with an intent, and that of the inbox.
    plan: intents::Boxes,
    stops: settings::Stops,
    /// How far down the notes of an empty conversation go.
    noted: gpui::Pixels,
    /// The page with a diff, and how often something was posted there.
    parts: Option<parts::Parts>,
    /// Those of pages that were left.
    shelf: Vec<parts::Parts>,
    /// The files that were looked at on the pages that were open, by page and session.
    seen: HashMap<(crate::aside::PageOf, String), crate::parts::Seen>,
    server: Arc<dyn crate::world::Server>,
    desktop: Arc<dyn crate::world::Desktop>,
    tickets: u64,
    /// The last name whose definition the page was asked for.
    defined: u64,
    /// The checkout without changes whose files are looked at.
    browses: Option<String>,
    /// The name under the mouse in the pane that follows the agent, by its line and place there,
    /// while a press goes to its definition.
    over: Option<(usize, std::ops::Range<usize>)>,
    runtime: Handle,
    ticking: bool,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// What a click does.
type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Only the first press of a double click.
fn once(click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Click {
    Box::new(move |e, window, cx| {
        if e.click_count() < 2 {
            click(e, window, cx);
        }
    })
}

/// Keys along with Cmd or Ctrl, and what they do.
fn keys(with: &str, what: &str) -> String {
    let first = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl "
    };
    format!("{first}{with} {what}")
}

impl Shell {
    /// A window on `desk`, whose effects run on `runtime`.
    pub fn new(
        desk: Desk,
        world: World,
        runtime: &Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (server, desktop) = (world.server.clone(), world.desktop.clone());
        let store = LocalStore::on(runtime, desk, Desking { world });
        let changed = Arc::new(Notify::new());
        let tell = changed.clone();
        store
            .observe(|d| d.rev, move |_| tell.notify_one())
            .forever();
        let run = store.run();
        let tasks = vec![
            cx.spawn_in(window, async move |_, _| run.await),
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    changed.notified().await;
                    if this.update_in(cx, Self::keep_step).is_err() {
                        return;
                    }
                }
            }),
        ];
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 12)
                .placeholder(MESSAGE)
        });
        let seek = cx.new(|cx| InputState::new(window, cx).placeholder("Type to search"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions"));
        let ask = cx.new(|cx| InputState::new(window, cx));
        let words = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 8));
        let intent = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 12));
        let seek_archive =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search the archive"));
        let seek_settings =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search the settings"));
        let subscriptions = vec![
            cx.subscribe_in(
                &seek_settings,
                window,
                |this, s, e: &InputEvent, window, cx| {
                    if matches!(e, InputEvent::Change) {
                        let text = s.read(cx).value().to_string();
                        this.send(Action::SeekSettings(text), window, cx);
                    }
                },
            ),
            cx.subscribe_in(&words, window, |this, m, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::Change) {
                    let m = m.read(cx);
                    let (text, caret) = (m.value().to_string(), m.cursor());
                    this.send(Action::DoBeside(Do::Typed { text, caret }), window, cx);
                    this.mind_pills(true, cx);
                }
            }),
            cx.subscribe_in(&intent, window, |this, m, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::Change) {
                    let text = m.read(cx).value().to_string();
                    this.send(Action::Intend { text, typed: true }, window, cx);
                }
            }),
            cx.subscribe_in(&message, window, |this, m, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::Change) {
                    let m = m.read(cx);
                    let (text, caret) = (m.value().to_string(), m.cursor());
                    this.act(Do::Typed { text, caret }, window, cx);
                    this.mind_pills(false, cx);
                }
            }),
            cx.subscribe_in(&seek, window, |this, s, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::Change) {
                    let text = s.read(cx).value().to_string();
                    this.act(Do::Seek(text), window, cx);
                }
            }),
            cx.subscribe_in(&search, window, |this, s, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::Change) {
                    let text = s.read(cx).value().to_string();
                    this.send(Action::Search(text), window, cx);
                }
            }),
            cx.subscribe_in(&ask, window, |this, s, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::Change) {
                    let text = s.read(cx).value().to_string();
                    this.send(Action::Words(text), window, cx);
                }
            }),
            cx.subscribe_in(
                &seek_archive,
                window,
                |this, s, e: &InputEvent, window, cx| {
                    if matches!(e, InputEvent::Change) {
                        let text = s.read(cx).value().to_string();
                        this.send(Action::SeekArchive(text), window, cx);
                    }
                },
            ),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.held.clear();
                }
                this.send(Action::Active(window.is_window_active()), window, cx);
            }),
            cx.observe_window_appearance(window, Self::keep_step),
            cx.on_focus_lost(window, Self::on_lost),
            cx.on_app_quit(|this, _| {
                this.keep_drafts();
                // An intent is with the server, which hears of what was asked for before the end.
                this.store.send(Action::Intents(crate::intents::Deed::Save));
                async {}
            }),
        ];
        let setting_box = cx.new(|cx| InputState::new(window, cx));
        let kind_box = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 24));
        let mut subscriptions = subscriptions;
        subscriptions.push(cx.subscribe_in(
            &setting_box,
            window,
            |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.setting_written(window, cx);
                }
            },
        ));
        let dark = is_dark(window);
        let look = if dark { Look::dark() } else { Look::light() };
        look.install(cx);
        let mut this = Self {
            store,
            look,
            looked: (String::new(), false, dark),
            message,
            seek,
            search,
            ask,
            seek_archive,
            seek_settings,
            setting_box,
            kind_box,
            kind_was: None,
            sets: None,
            secret: cx.new(|cx| InputState::new(window, cx).masked(true)),
            ssh_asks: 0,
            ssh_box: cx.focus_handle(),
            asked: None,
            focus: cx.focus_handle(),
            picker: cx.focus_handle(),
            box_is_for: MESSAGE.to_owned(),
            words_are_for: String::new(),
            list: UniformListScrollHandle::new(),
            offers: Default::default(),
            menu: None,
            menu_beside: false,
            filled: (0, 0),
            titled: String::new(),
            put: [(0, 0); 2],
            peeks: Default::default(),
            panes: HashMap::new(),
            paging: None,
            rows: Rc::default(),
            rows_of: 0,
            held: Vec::new(),
            side_list: UniformListScrollHandle::new(),
            away_list: UniformListScrollHandle::new(),
            tree: cx.focus_handle().tab_stop(true),
            tree_at: None,
            drags: Rc::default(),
            tree_was: None,
            tree_shows: false,
            agent: None,
            at_beside: false,
            at_side: false,
            asking: Vec::new(),
            asking_at: Default::default(),
            high: 800.,
            marks: Marks::default(),
            scrolls: false,
            folded: None,
            drawn: RefCell::new(None),
            colored: entries::Colored::default(),
            by_tab: false,
            enter: 0,
            wheel: 0.,
            drawer: None,
            drawn_at: (0, false, None),
            hidden: false,
            to_message: false,
            words,
            intent,
            beside: (0, 0),
            code_list: UniformListScrollHandle::new(),
            pair_moved: 0,
            terminal: terminal::Held::new(cx),
            plan: intents::Boxes::new(window, cx),
            stops: settings::Stops::default(),
            noted: px(0.),
            parts: None,
            shelf: Vec::new(),
            seen: HashMap::new(),
            server,
            desktop,
            tickets: 0,
            defined: 0,
            browses: None,
            over: None,
            runtime: runtime.clone(),
            ticking: false,
            _tasks: tasks,
            _subscriptions: subscriptions,
        };
        this.message.read(cx).focus_handle(cx).focus(window, cx);
        this.send(Action::Start, window, cx);
        this
    }

    /// The program ends, and what was typed a moment ago isn't written down yet.
    fn keep_drafts(&self) {
        self.store.with_state(|d| {
            if let Some(drafts) = d.unkept() {
                self.desktop.keep(drafts);
            }
        });
    }

    /// Has the store do something, and the window show it.
    pub fn send(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.takes_drawer(&action, window) {
            return cx.notify();
        }
        self.follow_sent(&action);
        self.store.send(action);
        self.keep_step(window, cx);
        if self.store.with_state(|d| d.browses) {
            self.store.send(Action::Browse(false));
            self.open_folder(window, cx);
        }
        if let Some(folder) = self.store.with_state(|d| d.opens.clone()) {
            self.store.send(Action::OpenFolder(None));
            cx.open_with_system(Path::new(&folder));
        }
    }

    /// Whoever sends something wants to see it and what comes of it, wherever they were reading.
    fn follow_sent(&mut self, action: &Action) {
        // Another line may come first now, and it may.
        if matches!(action, Action::Do(Do::Submit { .. })) {
            self.held.clear();
        }
        let gives = |d: &Desk| {
            let c = &d.in_view().chat;
            match action {
                Action::Do(Do::Submit { .. }) => c.draft().starts_with('/'),
                Action::Do(Do::Choose | Do::PickAt(_)) => c.menu.is_some(),
                Action::Do(Do::Slash(_)) => true,
                Action::Take(at) => {
                    let offer = d.offers().into_iter().nth(*at);
                    let runs = |a: &Action| matches!(a, Action::Command { .. });
                    offer.is_some_and(|o| o.go.iter().any(runs))
                }
                _ => false,
            }
        };
        let store = self.store.clone();
        store.with_state(|d| {
            if gives(d) {
                let t = d.in_view();
                self.panes.entry(t.id).or_default().listen(&t.chat);
            }
        });
        let id = self.store.with_state(|d| {
            let t = d.in_view();
            match action {
                Action::Do(Do::Submit { .. }) => {
                    (!t.chat.draft().trim().is_empty()).then_some(t.id)
                }
                Action::DoBeside(Do::Submit { .. }) => t.beside.as_ref().map(|b| b.id),
                _ => None,
            }
        });
        if let Some(p) = id.and_then(|id| self.panes.get_mut(&id)) {
            p.go_to_end();
        }
    }

    fn act(&mut self, it: Do, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::Do(it), window, cx);
    }

    /// What a click on something does to the session in view.
    fn does(&self, it: Do, cx: &Context<Self>) -> Click {
        if self.at_beside {
            return self.sends(move || Action::DoBeside(it.clone()), cx);
        }
        self.sends(move || Action::Do(it.clone()), cx)
    }

    /// The same for what is gone or something else once it was pressed. The second press of a double
    /// click would be for whatever came in its place.
    fn does_once(&self, it: Do, cx: &Context<Self>) -> Click {
        once(self.does(it, cx))
    }

    #[expect(clippy::unused_self, reason = "it reads as what this window does")]
    fn sends(&self, action: impl Fn() -> Action + 'static, cx: &Context<Self>) -> Click {
        Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.send(action(), window, cx);
        }))
    }

    /// The session in view, for a test.
    #[doc(hidden)]
    pub fn in_view(&self) -> String {
        self.store.with_state(|d| d.in_view().chat.session.clone())
    }

    /// The entry that lists what the last turn changed, for a test.
    #[doc(hidden)]
    pub fn last_changed(&self) -> Option<u64> {
        self.store.with_state(|d| {
            let mut all = d.in_view().chat.entries.iter().rev();
            let changed = |e: &&Entry| matches!(e.body, Body::Changed { .. });
            all.find(changed).map(|e| e.key)
        })
    }

    /// The first entry that is new in the session in view, for a test.
    #[doc(hidden)]
    pub fn news(&self) -> Option<u64> {
        self.store.with_state(|d| d.in_view().chat.news())
    }

    /// What isn't sent yet in the message box, and in the one beside, for a test.
    #[doc(hidden)]
    pub fn drafts(&self) -> (String, String) {
        self.store.with_state(|d| {
            let t = d.in_view();
            let beside = t.beside.as_ref().map(|b| b.chat.draft().to_owned());
            (t.chat.draft().to_owned(), beside.unwrap_or_default())
        })
    }

    /// What stands beside the conversation, for a test.
    #[doc(hidden)]
    pub fn beside_is(&self) -> Option<What> {
        self.store
            .with_state(|d| d.in_view().beside.as_ref().map(|b| b.what.clone()))
    }

    /// Whether the end of the conversation is in view, for a test.
    #[doc(hidden)]
    pub fn at_end(&self) -> bool {
        let id = self.store.with_state(|d| d.in_view().id);
        self.panes
            .get(&id)
            .is_some_and(|p| p.list.is_following_tail())
    }

    /// Where the conversation ends in the window, for a test.
    #[doc(hidden)]
    pub fn view_bottom(&self) -> f32 {
        let id = self.store.with_state(|d| d.in_view().id);
        let pane = self.panes.get(&id);
        pane.map_or(0., |p| f32::from(p.list.viewport_bounds().bottom()))
    }

    /// Whether the box over the window is there, for a test.
    #[doc(hidden)]
    pub fn has_palette(&self) -> bool {
        self.store.with_state(|d| d.palette.is_some())
    }

    /// What was looked for in the box over the window and the line that is chosen, for a test.
    #[doc(hidden)]
    pub fn palette_at(&self) -> Option<(String, String)> {
        self.store.with_state(|d| {
            let p = d.palette.as_ref()?;
            let line = d.offers().get(p.at).map(|o| o.label.clone());
            Some((p.text.clone(), line.unwrap_or_default()))
        })
    }

    /// The shells that are open, for a test.
    #[doc(hidden)]
    pub fn terminals(&self) -> Vec<u64> {
        self.store
            .with_state(|d| d.terminals.iter().map(|t| t.id).collect())
    }

    /// Whether it is drawn again by itself, for a test.
    #[doc(hidden)]
    pub fn moves(&self) -> bool {
        self.store.with_state(Desk::moves)
    }

    /// Changes whenever it is to be drawn again, for a test.
    #[doc(hidden)]
    pub fn drawings(&self) -> u64 {
        self.store.with_state(|d| d.rev)
    }

    /// The intent in the box beside the conversation, for a test.
    #[doc(hidden)]
    pub fn intent(&self) -> String {
        self.store.with_state(|d| {
            let b = d.in_view().beside.as_ref();
            b.map(|b| b.intent.clone()).unwrap_or_default()
        })
    }

    /// Which line of the tree has this title, for a test.
    #[doc(hidden)]
    pub fn row_of(&self, title: &str) -> Option<usize> {
        self.rows.iter().position(|r| match r {
            Row::Session(n) => n.title == title,
            Row::Sub(s) => s.title == title,
            Row::Machine { name, .. } => name == title,
            Row::Head { calls, .. } => calls.iter().any(|c| c.group.name() == title),
            _ => false,
        })
    }

    /// Puts what the window keeps itself in step with the store, and draws it.
    fn keep_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.with_state(|d| {
            self.go_along(d);
            let t = d.in_view();
            let c = &t.chat;
            if self.filled != (t.id, t.refill) {
                self.filled = (t.id, t.refill);
                self.fill_box(false, c, window, cx);
            }
            let beside = t.beside.as_ref().map(|b| (b.id, b.puts, &b.put));
            let puts = [Some((t.id, t.puts, &t.put)), beside];
            for (at, (id, n, put)) in puts
                .into_iter()
                .enumerate()
                .filter_map(|(i, p)| Some((i, p?)))
            {
                let was = std::mem::replace(&mut self.put[at], (id, n));
                if let Some(put) = put.as_ref().filter(|_| was.0 == id && was.1 != n) {
                    self.put_in_box(at == 1, put, window, cx);
                }
            }
            if d.picks_beside() {
                self.menu_beside = true;
            }
            self.mind_menu(d.picking().menu.as_ref(), window, cx);
            let hint = c.box_is_for().unwrap_or_else(|| MESSAGE.to_owned());
            if self.box_is_for != hint {
                self.box_is_for.clone_from(&hint);
                self.message
                    .update(cx, |m, cx| m.set_placeholder(hint, window, cx));
            }
            self.mind_ask(d.palette.as_ref().map(|p| p.purpose), window, cx);
            let writes = d.settings.as_ref().and_then(|s| s.writes.as_ref());
            let kind = d.settings.as_ref().and_then(|s| c.kind(s.kind.as_ref()?));
            let value = match writes {
                Some((part, key)) if part == kinds::PART => {
                    kind.map_or_else(String::new, |k| kinds::kind_value(k, key))
                }
                w => w.map_or("", |w| c.setting(&w.1)).to_owned(),
            };
            self.mind_kind(kind, window, cx);
            self.mind_setting(writes, &value, window, cx);
            if d.settings.is_none() {
                self.settings_left(window, cx);
            }
            self.mind_ssh(d.asked().map(|a| &a.1), window, cx);
            let look = (
                d.looks("theme").to_owned(),
                d.looks("colorblind") == "true",
                is_dark(window),
            );
            if self.looked != look {
                let dark = match look.0.as_str() {
                    "dark" => true,
                    "light" => false,
                    _ => look.2,
                };
                let mut l = if dark { Look::dark() } else { Look::light() };
                if look.1 {
                    l = l.without_red_and_green();
                }
                if l != self.look {
                    self.look = l;
                    self.colored.forget();
                    l.install(cx);
                }
                self.looked = look;
            }
            if zoom_to(d.looks("text_size").parse().unwrap_or(100.)) {
                window.set_rem_size(px(16.));
                self.colored.forget();
                self.look.install(cx);
                self.panes.values().for_each(|p| p.list.remeasure());
            }
            let title = if c.title.is_empty() {
                "cheaphand".to_owned()
            } else {
                cheaphand_text::one_line(&c.title)
            };
            if self.titled != title {
                window.set_window_title(&title);
                self.titled = title;
            }
            self.rows_in_step(d);
            self.panes.retain(|id, _| d.has_pane(*id));
            let agent = t.beside.as_ref().and_then(|b| match &b.what {
                What::Agent(call) => Some(call.clone()),
                _ => None,
            });
            if self.agent != agent {
                self.agent = agent;
                // Its line in the conversation takes less room now, or more again.
                self.panes.entry(t.id).or_default().list.remeasure();
            }
            self.mind_beside(t.beside.as_ref(), window, cx);
            self.mind_parts(d, window, cx);
            self.mind_plan(d, window, cx);
            let pane = self.panes.entry(t.id).or_default();
            pane.keep_step(c);
            pane.mind_begin(!c.is_part());
            self.marks
                .follow(copying::talk_area(t.id), |r| pane.find(r));
            pane.mind_news(c);
            pane.mind_answer(c);
            if c.found.is_some() || c.reveal.is_some() {
                pane.show_place(c);
                let store = self.store.clone();
                window.defer(cx, move |_, _| store.send(Action::Do(Do::Revealed)));
            }
        });
        cx.notify();
    }

    /// Has the window show all of it larger or smaller, from now on.
    fn resize(&mut self, larger: bool, window: &mut Window, cx: &mut Context<Self>) {
        let now = self
            .store
            .with_state(|d| d.looks("text_size").parse().unwrap_or(100.));
        let value = next_size(now, larger).to_string();
        let key = "text_size".to_owned();
        self.send(Action::SetSetting { key, value }, window, cx);
    }

    /// The keys go where the list wants them, and back to the message box after it.
    fn mind_menu(&mut self, m: Option<&Menu>, window: &mut Window, cx: &mut Context<Self>) {
        let now = m.map(|m| (m.title.clone(), m.typed));
        if let Some(m) = m {
            self.list
                .scroll_to_item(m.at, gpui::ScrollStrategy::Nearest);
        }
        if self.menu == now {
            return;
        }
        let was = std::mem::replace(&mut self.menu, now);
        match m {
            Some(m) if !m.typed => {
                if m.sought.is_some() {
                    let text = m.sought.clone().unwrap_or_default();
                    self.seek.update(cx, |s, cx| s.set_value(text, window, cx));
                    self.seek.read(cx).focus_handle(cx).focus(window, cx);
                } else {
                    self.picker.focus(window, cx);
                }
            }
            _ if was.is_some_and(|w| !w.1) => {
                let boxes = [&self.message, &self.words].map(|b| b.read(cx).focus_handle(cx));
                let beside = std::mem::take(&mut self.menu_beside);
                // Whoever left the list by writing goes on in that box.
                if boxes.iter().any(|b| b.is_focused(window)) {
                    return;
                }
                if beside {
                    self.words.read(cx).focus_handle(cx).focus(window, cx);
                } else {
                    self.write_on(window, cx);
                }
            }
            _ => {}
        }
    }

    /// The keys go to the box over the window while it is there.
    fn mind_ask(&mut self, now: Option<Purpose>, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked == now {
            return;
        }
        self.asked = now;
        if let Some(p) = now {
            let palette = self.store.with_state(|d| d.palette.clone());
            let text = palette.map(|p| p.text).unwrap_or_default();
            self.ask.update(cx, |s, cx| {
                s.set_value(text, window, cx);
                s.set_placeholder(p.words().1, window, cx);
                if p == Purpose::Rename {
                    // Typing replaces it, and copying copies it.
                    s.select_all(window, cx);
                }
            });
            self.ask.read(cx).focus_handle(cx).focus(window, cx);
        } else {
            self.write_on(window, cx);
        }
    }

    /// The keys go to the message box.
    fn write_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.with_state(|d| d.settings.is_some()) {
            // There is none on that page.
            return self.to_settings(window, cx);
        }
        self.by_tab = false;
        if self.store.with_state(|d| d.plan.inbox) {
            return self.plan.focus.focus(window, cx);
        }
        self.message.read(cx).focus_handle(cx).focus(window, cx);
    }

    /// A button that was pressed with the mouse doesn't keep the keys, so that Enter doesn't press it
    /// again. Nor does the tree: who clicks a session wants to write in it.
    fn let_go(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.marks.after_press();
        let Some(was) = window.focused(cx) else {
            return;
        };
        let own = [&self.picker, &self.terminal.focus];
        // The box over the window isn't drawn yet where a quick press opened it.
        let asks = self.ask.read(cx).focus_handle(cx).is_focused(window);
        let takes = asks || own.iter().any(|f| f.contains_focused(window, cx));
        if takes || Self::in_text(window) {
            return;
        }
        // There the keys do something without a box.
        let shell = if self.store.with_state(|d| d.plan.inbox) {
            self.plan.focus.clone()
        } else {
            self.focus.clone()
        };
        window.defer(cx, move |window, cx| {
            if window.focused(cx) == Some(was) {
                shell.focus(window, cx);
            }
        });
    }

    /// What is typed after a click on something that takes no keys, or after text was marked, goes to
    /// the message box.
    fn stray_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        let on_page = |d: &Desk| d.settings.as_ref().is_some_and(|s| s.writes.is_none());
        if self.store.with_state(on_page)
            && !m.modified()
            && !self.has_menu()
            && matches!(self.at(window, cx), reach::At::Thing | reach::At::Nowhere)
            && self.settings_key(&k.key, window, cx)
        {
            return cx.stop_propagation();
        }
        // Letters on the list of settings look for one, as they do in the terminal.
        let on_list = |d: &Desk| {
            (d.settings.as_ref()).is_some_and(|s| s.writes.is_none() && s.kind.is_none())
        };
        let letter = k.key_char.as_ref().is_some_and(|c| !c.trim().is_empty()) && k.key != "enter";
        if letter
            && !(m.control || m.alt || m.platform)
            && self.store.with_state(on_list)
            && !self.has_menu()
            && matches!(self.at(window, cx), reach::At::Thing | reach::At::Nowhere)
        {
            cx.stop_propagation();
            self.stops.go(px(0.));
            self.seek_settings
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
            let k = k.clone();
            window.defer(cx, move |window, cx| {
                window.dispatch_keystroke(k, cx);
            });
            return;
        }
        // Text that was marked has the keys, to be copied.
        let marked = self.has_marked(window);
        let moves = matches!(k.key.as_str(), "enter" | "up" | "down");
        let writes = k.key_char.is_some() && !(marked && moves);
        let here = self.focus.is_focused(window);
        if !(here && (writes || moves) || marked && writes) || m.control || m.alt || m.platform {
            return;
        }
        if !self.hidden {
            cx.stop_propagation();
            self.write_on(window, cx);
            let k = k.clone();
            window.defer(cx, move |window, cx| {
                window.dispatch_keystroke(k, cx);
            });
        }
    }

    /// The same for what is pasted.
    fn on_stray_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window) && !self.hidden {
            self.write_on(window, cx);
            window.defer(cx, |window, cx| {
                window.dispatch_action(Box::new(Paste), cx);
            });
        } else {
            cx.propagate();
        }
    }

    /// Draws again after a moment, while something moves by itself.
    fn mind_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ticking || !self.store.with_state(Desk::moves) {
            return;
        }
        self.ticking = true;
        let pace = self.store.with_state(Desk::pace);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(pace).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.ticking = false;
                this.send(Action::Tick, window, cx);
            });
        })
        .detach();
    }

    fn open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Work here".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(cwd) = paths.first().map(PathBuf::as_path) else {
                return;
            };
            let cwd = cwd.display().to_string();
            let _ = this.update_in(cx, |this, window, cx| {
                this.send(Action::InFolder(Some(cwd)), window, cx);
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ keys

    /// Whether the keys are for the question in view.
    fn is_answering(&self) -> bool {
        self.store.with_state(|d| {
            let c = &d.in_view().chat;
            c.answers_now() && c.draft().is_empty() && !self.hidden
        })
    }

    /// Whether several questions are asked at once, in the conversation or in the pane beside it.
    fn has_pages(&self, beside: bool) -> bool {
        let pages = |c: &Chat| c.answers_now() && c.form().is_some_and(Form::has_pages);
        self.store.with_state(|d| {
            let t = d.in_view();
            match (beside, t.beside.as_ref()) {
                (true, b) => b.is_some_and(|b| pages(&b.chat)),
                (false, _) => pages(&t.chat) && !self.hidden,
            }
        })
    }

    /// What a single key answers, where a question is in view and nothing is written yet. It is for
    /// the box that the keys are in; any other letter goes there.
    fn answer_by(&self, e: &KeyDownEvent, window: &Window, cx: &Context<Self>) -> Option<Action> {
        let k = &e.keystroke;
        let m = k.modifiers;
        if e.is_held || m.alt || m.platform || self.asked.is_some() {
            return None;
        }
        let declines = m.control && !m.shift && k.key == "d";
        let key = if declines {
            None
        } else if m.control {
            return None;
        } else {
            let mut chars = k.key_char.as_ref()?.chars();
            Some(chars.next().filter(|_| chars.next().is_none())?)
        };
        let asks = |d: &Desk| {
            let t = d.in_view();
            let beside = t.beside.as_ref();
            !t.chat.questions.is_empty() || beside.is_some_and(|b| !b.chat.questions.is_empty())
        };
        if !self.store.with_state(asks) {
            return None;
        }
        // Nothing moves while a question waits, so the clock stood still since it came.
        self.store.send(Action::Tick);
        let beside = self.words.read(cx).focus_handle(cx).is_focused(window);
        let main = matches!(self.at(window, cx), reach::At::Message | reach::At::Nowhere);
        self.store.with_state(|d| {
            let t = d.in_view();
            let b = t.beside.as_ref();
            let c = match b {
                Some(b) if beside => &b.chat,
                _ if main && !self.hidden => &t.chat,
                _ => return None,
            };
            let q = c.questions.first()?;
            // One of a sub-agent that is open stands beside, and is answered there.
            let there = !beside && b.is_some_and(|b| b.chat.questions.iter().any(|o| o.id == q.id));
            if there || c.menu.is_some() || !c.takes_answers() {
                return None;
            }
            let it = match key {
                None => c.form().filter(|_| c.answers_now()).map(|_| Do::Decline)?,
                _ if !c.draft().is_empty() => return None,
                Some(' ') if c.ticks() => Do::Tick,
                Some(key) => Do::Answer(c.answer_of(key)?),
            };
            Some(if beside {
                Action::DoBeside(it)
            } else {
                Action::Do(it)
            })
        })
    }

    /// Whether the keys go to the message box of the pane beside the conversation.
    fn writes_beside(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.words.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Whether the keys there are for a question, while nothing is written.
    fn asks_beside(&self, window: &Window, cx: &Context<Self>) -> bool {
        let asks = |d: &Desk| {
            let b = d.in_view().beside.as_ref();
            b.is_some_and(|b| b.chat.answers_now() && b.chat.draft().is_empty())
        };
        self.writes_beside(window, cx) && self.store.with_state(asks)
    }

    fn has_menu(&self) -> bool {
        self.menu.is_some()
    }

    /// Whether this Enter only comes because it is held. It did what it was for already, and where
    /// that led there may be something that it would send or choose unseen.
    fn enter_repeats(&mut self) -> bool {
        const FIRST: u64 = 700;
        const NEXT: u64 = 150;
        let now = self.desktop.now();
        let repeats = now < self.enter;
        self.enter = self.enter.max(now + if repeats { NEXT } else { FIRST });
        repeats
    }

    fn on_send(&mut self, _: &Send, window: &mut Window, cx: &mut Context<Self>) {
        if self.enter_repeats() {
            return;
        }
        if let Some(at) = self.store.with_state(|d| d.palette.as_ref().map(|p| p.at)) {
            return self.send(Action::Take(at), window, cx);
        }
        if let reach::At::Sessions(sought) = self.at(window, cx) {
            if sought {
                self.leave_filter(true, window, cx);
            }
            return;
        }
        let it = if self.has_menu() {
            Do::Choose
        } else {
            Do::Submit { queue: false }
        };
        self.act(it, window, cx);
    }

    /// The page in view has a box of its own to look for something.
    fn on_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (settings, archive) = { &self.store }.with_state(|d| {
            let all = |s: &SettingsPage| s.kind.is_none();
            (d.settings.as_ref().map(all), d.archive.is_some())
        });
        let seek = match settings {
            Some(true) => {
                self.stops.go(px(0.));
                &self.seek_settings
            }
            Some(false) => return,
            None if archive => &self.seek_archive,
            None => return self.act(Do::Find, window, cx),
        };
        seek.read(cx).focus_handle(cx).focus(window, cx);
    }

    fn on_send_later(&mut self, _: &SendLater, window: &mut Window, cx: &mut Context<Self>) {
        self.act(Do::Submit { queue: true }, window, cx);
    }

    fn on_send_now(&mut self, _: &SendNow, window: &mut Window, cx: &mut Context<Self>) {
        let it = if self.writes_beside(window, cx) {
            Action::DoBeside(Do::Force)
        } else {
            Action::Do(Do::Force)
        };
        self.send(it, window, cx);
    }

    fn on_new_line(&mut self, _: &NewLine, window: &mut Window, cx: &mut Context<Self>) {
        self.message.update(cx, |m, cx| m.insert("\n", window, cx));
    }

    fn on_complete(&mut self, _: &Complete, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_menu() {
            let sizes = |d: &Desk| {
                let m = d.picking().menu.as_ref();
                m.is_some_and(|m| m.any_levels() || m.table.is_some())
            };
            let it = if self.store.with_state(sizes) {
                Do::TurnSize
            } else {
                Do::Complete
            };
            self.act(it, window, cx);
        } else if self.is_answering() || self.has_pages(false) {
            self.act(Do::Amend, window, cx);
        } else if !self.open_paste_here(window, cx) {
            self.on_tab(false, window, cx);
        }
    }

    /// Left and right change how hard the chosen model thinks and how long an answer holds, and
    /// move in the text elsewhere.
    fn on_turn(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let turns = |d: &Desk| {
            let m = d.picking().menu.as_ref();
            m.is_some_and(|m| m.table.is_some() || m.chosen().is_some_and(|i| i.levels.len() > 1))
        };
        if self.store.with_state(turns) {
            self.act(Do::Turn { back }, window, cx);
        } else if self.asks_beside(window, cx) {
            self.send(Action::DoBeside(Do::TurnAnswer { back }), window, cx);
        } else if self.is_answering() && !self.writes_beside(window, cx) {
            self.act(Do::TurnAnswer { back }, window, cx);
        } else {
            cx.propagate();
        }
    }

    /// Marks the session that the keys are at in the tree, or the one in view, as unread or read.
    fn on_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.tree.is_focused(window).then(|| self.tree_at.clone());
        let marked = self.store.with_state(|d| {
            let at = at.flatten().map(|at| at.session);
            let session = at.unwrap_or(d.in_view().chat.session.clone());
            let unread = d.entry_of(&session).is_some_and(|s| s.about.unread > 0);
            (session, !unread)
        });
        let (session, on) = marked;
        if !session.is_empty() {
            self.send(Action::Unread { session, on }, window, cx);
        }
    }

    /// Whether the end of the conversation shows, once that is laid out.
    fn mind_end(&self, state: &gpui::ListState, window: &mut Window, cx: &mut Context<Self>) {
        let state = state.clone();
        cx.defer_in(window, move |this, window, cx| {
            let last = state.item_count().checked_sub(1);
            let end = last.and_then(|at| state.bounds_for_item(at));
            let bottom = state.viewport_bounds().bottom() + px(4.);
            let shows = end.is_some_and(|b| b.bottom() <= bottom);
            let front = this.store.with_state(|d| d.front);
            if let Some(p) = this.panes.get_mut(&front) {
                p.let_go(shows);
                let near = p.is_near_begin();
                if near && this.store.with_state(|d| d.in_view().chat.lacks_earlier()) {
                    this.act(Do::NearsBegin, window, cx);
                }
            }
            let shows = shows || state.is_following_tail();
            if this.store.with_state(|d| d.at_end) != shows {
                this.send(Action::AtEnd(shows), window, cx);
            }
        });
    }

    fn on_step(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked.is_some() {
            return self.send(Action::StepOffer { back }, window, cx);
        }
        if matches!(self.at(window, cx), reach::At::Sessions(_)) {
            return self.leave_filter(false, window, cx);
        }
        if self.has_menu() {
            return self.act(Do::Step { back }, window, cx);
        }
        if self.asks_beside(window, cx) {
            return self.send(Action::DoBeside(Do::StepAnswer { back }), window, cx);
        }
        if self.writes_beside(window, cx) {
            // What waits there comes back into that box.
            let waits = |d: &Desk| {
                let b = d.in_view().beside.as_ref();
                b.is_some_and(|b| b.chat.draft().is_empty() && !b.chat.line().is_empty())
            };
            if back && self.store.with_state(waits) {
                return self.send(Action::DoBeside(Do::Recall { back }), window, cx);
            }
            return cx.propagate();
        }
        if self.step_block(back, window, cx) {
            return;
        }
        let m = self.message.read(cx);
        let (text, caret) = (m.value(), m.cursor());
        let edge = if back {
            !text[..caret].contains('\n')
        } else {
            !text[caret..].contains('\n')
        };
        let answers = self.store.with_state(|d| d.in_view().chat.answers_now());
        if edge && answers {
            self.act(Do::StepAnswer { back }, window, cx);
        } else if edge {
            self.act(Do::Recall { back }, window, cx);
        } else {
            cx.propagate();
        }
    }

    /// Goes to the session under or over the one in view.
    fn on_session(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let session = |r: &Row| match r {
            Row::Session(n) => Some((n.go(), n.front)),
            _ => None,
        };
        let rows: Vec<_> = self.rows.iter().filter_map(session).collect();
        let n = rows.len();
        let next = match rows.iter().position(|r| r.1) {
            Some(at) => (at + if back { n - 1 } else { 1 }) % n,
            None if back => n.saturating_sub(1),
            None => 0,
        };
        if let Some(to) = rows.get(next) {
            self.send(to.0.clone(), window, cx);
        }
    }
}

fn is_dark(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Opens a page in the browser. The model or another machine may have written the address, so nothing
/// but pages opens: any other kind could start a program here.
fn open_page(url: &str, cx: &gpui::App) {
    if is_page(url) {
        cx.open_url(url);
    }
}

/// Shows a file in its folder. The model may have named it, and opening it could run it.
fn show_file(path: &str, cx: &gpui::App) {
    cx.reveal_path(Path::new(path));
}

fn is_page(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// A picture of the program's own, in the color of the text around it unless it gets another.
fn icon(name: &'static str, size: f32) -> gpui::Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(size))
        .flex_none()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.mind_time(window, cx);
        self.marks.forget();
        let l = self.look;
        self.mind_drawer(window);
        let (sidebar, panel, _) = self.split(window);
        self.high = unzoomed(window.viewport_size().height);
        if self.store.with_state(|d| d.terminal_in_view().is_some()) {
            self.high -= terminal::high(window);
        }
        let act = |it: Do| {
            cx.listener(move |this: &mut Self, (), window, cx| this.act(it.clone(), window, cx))
        };
        let (settings, models) = (
            act(Do::Slash("settings".into())),
            act(Do::Slash("model".into())),
        );
        let earlier = act(Do::Earlier);
        let (mode, permissions) = (act(Do::NextMode), act(Do::NextPermissions));
        let behind = act(Do::Background);
        div()
            .key_context("Shell")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::stray_key))
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key != "escape" {
                    this.calm();
                }
                if let Some(it) = this.answer_by(e, window, cx) {
                    cx.stop_propagation();
                    this.send(it, window, cx);
                }
            }))
            .capture_key_up(cx.listener(|this, e: &gpui::KeyUpEvent, _, _| {
                if e.keystroke.key == "enter" {
                    this.enter = 0;
                }
            }))
            .capture_any_mouse_down(cx.listener(|this, e, window, cx| {
                this.marks.before_press();
                if this.open_again(e, window, cx) {
                    return cx.stop_propagation();
                }
                this.calm();
                this.unmark_review(cx);
            }))
            .capture_any_mouse_up(cx.listener(Self::let_go))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(l.ground)
            .text_color(l.text)
            .font_family(SANS)
            // Code is shown by the letters that are in it.
            .font_features(gpui::FontFeatures::disable_ligatures())
            .text_size(px(14.))
            .line_height(px(22.))
            .on_action(cx.listener(Self::on_send))
            .on_action(cx.listener(Self::on_send_later))
            .on_action(cx.listener(Self::on_send_now))
            .on_action(cx.listener(|this, _: &CloseBeside, window, cx| {
                this.on_escape(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Next, window, cx| {
                if this.writes_beside(window, cx) && this.store.with_state(Desk::picks_beside) {
                    return this.send(Action::DoBeside(Do::Complete), window, cx);
                }
                let pages = this.writes_beside(window, cx) && this.has_pages(true);
                if pages || this.asks_beside(window, cx) {
                    return this.send(Action::DoBeside(Do::Amend), window, cx);
                }
                if !this.open_paste_here(window, cx) {
                    this.on_tab(false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Before, window, cx| {
                if this.writes_beside(window, cx) && this.has_pages(true) {
                    let it = Do::TurnPage { back: true };
                    return this.send(Action::DoBeside(it), window, cx);
                }
                this.on_tab(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &AgentBefore, window, cx| {
                this.send(Action::NextTo { back: true }, window, cx);
            }))
            .on_action(cx.listener(|this, _: &AgentAfter, window, cx| {
                this.send(Action::NextTo { back: false }, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Agents, window, cx| {
                this.send(Action::Palette(Some(Purpose::Agents)), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SendBeside, window, cx| {
                if this.enter_repeats() {
                    return;
                }
                let it = if this.store.with_state(Desk::picks_beside) {
                    Do::Choose
                } else {
                    Do::Submit { queue: false }
                };
                this.send(Action::DoBeside(it), window, cx);
            }))
            .on_action(cx.listener(|this, _: &StopOne, window, cx| {
                this.on_list(Do::StopOne(None), window, cx);
            }))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_mark_all))
            .on_action(cx.listener(Self::on_stray_paste))
            .on_action(cx.listener(Self::on_new_line))
            .on_action(cx.listener(Self::on_complete))
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.on_escape(window, cx)))
            .on_action(cx.listener(|this, _: &Less, window, cx| this.on_turn(true, window, cx)))
            .on_action(cx.listener(|this, _: &More, window, cx| this.on_turn(false, window, cx)))
            .on_action(cx.listener(|this, _: &MarkUnread, window, cx| this.on_unread(window, cx)))
            .on_action(cx.listener(|this, _: &Up, window, cx| this.on_step(true, window, cx)))
            .on_action(cx.listener(|this, _: &Down, window, cx| this.on_step(false, window, cx)))
            .on_action(cx.listener(|this, _: &PageUp, window, cx| {
                this.on_page(talk::Far::Up, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PageDown, window, cx| {
                this.on_page(talk::Far::Down, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToBegin, window, cx| {
                this.on_page(talk::Far::Begin, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToEnd, window, cx| {
                this.on_page(talk::Far::End, window, cx);
            }))
            .on_action(move |_: &Settings, window, cx| settings(&(), window, cx))
            .on_action(move |_: &Models, window, cx| models(&(), window, cx))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.on_find(window, cx)))
            .on_action(move |_: &Earlier, window, cx| earlier(&(), window, cx))
            .on_action(move |_: &NextMode, window, cx| mode(&(), window, cx))
            .on_action(move |_: &NextPermissions, window, cx| permissions(&(), window, cx))
            .on_action(move |_: &ToBackground, window, cx| behind(&(), window, cx))
            .on_action(cx.listener(|this, _: &NewSession, window, cx| {
                this.send(Action::Add, window, cx);
                if this.store.with_state(|d| d.palette.is_none()) {
                    this.write_on(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| {
                this.open_folder(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSessions, window, cx| {
                this.send(Action::Sidebar, window, cx);
            }))
            .on_action(cx.listener(|this, _: &TogglePanel, window, cx| {
                this.send(Action::Panel, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Larger, window, cx| this.resize(true, window, cx)))
            .on_action(cx.listener(|this, _: &Smaller, window, cx| this.resize(false, window, cx)))
            .on_action(cx.listener(|this, _: &ToTree, window, cx| this.on_tree(window, cx)))
            .on_action(cx.listener(|this, _: &OpenArchive, window, cx| {
                this.send(Action::Archive, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoTo, window, cx| {
                this.send(Action::Palette(Some(Purpose::Go)), window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextLine, window, cx| {
                this.step_line(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &LineBefore, window, cx| {
                this.step_line(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &WayBack, window, cx| {
                this.send(Action::WayBack, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextSession, window, cx| {
                this.on_session(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &LastSession, window, cx| {
                this.on_session(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToDefinition, _, cx| this.on_definition(false, cx)))
            .on_action(cx.listener(|this, _: &PeekAtDefinition, _, cx| {
                this.on_definition(true, cx);
            }))
            .on_action(cx.listener(|this, _: &BackFromDefinition, _, cx| this.on_back(cx)))
            .on_action(cx.listener(|this, _: &TogglePair, window, cx| {
                this.send(Action::Pair(Pairing::Toggle), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTerminal, window, cx| {
                this.toggle_terminal(window, cx);
            }))
            .on_action(cx.listener(|this, _: &inbox::SayIt, window, cx| this.say_it(window, cx)))
            .on_action(cx.listener(|this, _: &inbox::LineThere, window, cx| {
                this.plan
                    .reply
                    .update(cx, |b, cx| b.insert("\n", window, cx));
            }))
            .on_action(cx.listener(|this, _: &AllChanges, window, cx| {
                this.send(Action::AllChanges, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SendNotes, window, cx| {
                this.send(Action::SendNotes, window, cx);
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .child(self.top(window, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(sidebar, |e| e.child(self.sidebar(window, cx)))
                    .child({
                        let alone = self.alone(window);
                        // The agent writes nothing more there before it has its answer.
                        let asks = |d: &Desk| !d.in_view().chat.questions.is_empty();
                        let asks = alone && self.store.with_state(asks);
                        let sheet = self.store.with_state(|d| d.plan.inbox);
                        let beside = (!sheet).then(|| self.beside(window, cx)).flatten();
                        let beside = beside.or_else(|| (!asks && !sheet).then(|| self.pair(cx))?);
                        let covered = beside.is_some() && alone;
                        let page = if covered {
                            None
                        } else {
                            let page = self.settings(cx);
                            let page = page.or_else(|| self.archive(window, cx));
                            let page = page.or_else(|| self.sheet(window, cx));
                            page.or_else(|| self.review(window, cx))
                        };
                        self.mind_message(covered || page.is_some(), window, cx);
                        let main = match page {
                            None if covered => None,
                            None => Some(self.talk(window, cx)),
                            page => page,
                        };
                        let both = div().flex_1().min_h_0().flex();
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .on_drop(cx.listener(Self::on_files))
                            .on_drag_move(Self::on_files_over)
                            .child(both.children(main).children(beside))
                            .children(self.terminal(window, cx))
                    })
                    .when(panel, |e| e.child(self.panel(window, cx)))
                    .children(self.drawer(window, cx)),
            )
            .children(self.palette(window, cx))
            .children(self.ssh(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::is_page;

    /// These show what the model and other machines write.
    #[test]
    fn what_others_name_is_opened_in_no_other_way() {
        for (name, text) in [
            ("beside", include_str!("shell/beside.rs")),
            ("entries", include_str!("shell/entries.rs")),
            ("intents", include_str!("shell/intents.rs")),
            ("panel", include_str!("shell/panel.rs")),
            ("review", include_str!("shell/review.rs")),
            ("side", include_str!("shell/side.rs")),
        ] {
            for way in ["open_url(", "open_with_system("] {
                assert!(!text.contains(way), "{name}: {way}");
            }
        }
    }

    #[test]
    fn only_pages_open_in_the_browser() {
        assert!(is_page("https://github.com/a/b/pull/1") && is_page("http://localhost:3000"));
        for bad in [
            "",
            "file:///x.desktop",
            "httpx://a",
            "vscode://a",
            "/bin/x",
            "javascript:x",
        ] {
            assert!(!is_page(bad), "{bad}");
        }
    }
}
