//! Runs the window: waits for keys, for the server and for the clock, and draws what changed.

use std::future::{pending, poll_fn};
use std::io::{self, BufWriter, Stdout, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;
use std::time::Duration;

use cheaphand_client::{
    Arrived, Client, Events, Fleet, News, NoServer, NotMoved, Own, Place, Said, ShowIt, Stop, Told,
    open_app, show_in_desktop,
};
use cheaphand_protocol::{Haul, Leg, OpenSession, RpcError};
use cheaphand_view::{Ask, CarryWish, Chat, EPOCH, Effect, HERE, History, Leaving, MachineWish};
use crossterm::cursor::{SetCursorStyle, Show};
use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, Event, EventStream, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{
    BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate, EnterAlternateScreen,
    LeaveAlternateScreen, SetTitle, disable_raw_mode, enable_raw_mode,
};
use crossterm::{execute, queue};
use futures_util::StreamExt;
use ratatui_core::terminal::Terminal;
use ratatui_crossterm::CrosstermBackend;
use rustix::termios::{OptionalActions, tcgetattr, tcsetattr};
use serde_json::{Value, json};
use terminal_colorsaurus::{QueryOptions, color_palette};
use thiserror::Error;
use tokio::process::Command;
use tokio::runtime::Handle;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, sleep_until};

use crate::both::{Both, Who};
use crate::keys::{Act, help};
use crate::machines::{Machines, short};
use crate::screen::{Screen, on_a_mac};
use crate::status::Status;
use crate::theme::{Backdrop, Theme};
use crate::tree::{Planner, To, Want};
use crate::{clipboard, notify};

/// What the window begins with.
pub struct Start {
    /// The folder of cheaphand's settings and sessions, and the user's home directory.
    pub home: PathBuf,
    pub user_home: String,
    /// Where the server is, and the connection to it if there is one already.
    pub place: Place,
    pub link: Option<(Client, Events)>,
    /// The settings of this machine, for a session on another one.
    pub own: Option<Arc<dyn Own>>,
    /// Where the server's complaints go.
    pub log: Option<std::fs::File>,
    pub cwd: String,
    /// What the command line asks of the session.
    pub opening: OpenSession,
    /// The session to go on with, or empty.
    pub resume: String,
    /// Show all sessions first, to go on with one of them.
    pub lists: bool,
    /// The first message, or empty. It may be a slash command.
    pub message: String,
    /// How a time, in milliseconds of Unix time, is written on this machine.
    pub clock: fn(u64) -> String,
    /// `dark` or `light`; anything else goes by the terminal's background.
    pub theme: String,
    /// It has a background of its own, and not the terminal's.
    pub own_ground: bool,
    /// Blue and orange in place of green and red.
    pub colorblind: bool,
}

#[derive(Debug, Error)]
pub enum CantShow {
    #[error(transparent)]
    Server(#[from] NoServer),
    /// There is no server, and why.
    #[error("{0}")]
    Away(String),
    #[error("The terminal can't be used: {0}.")]
    Terminal(#[from] io::Error),
}

/// Whose question it was, the machine that was asked, the question and the answer.
type Answered = (Who, String, Ask, Result<Value, String>);
/// What comes of moving a session.
enum Hauled {
    Weighed(Box<Result<Haul, String>>),
    Leg(Leg),
    Done(Box<Haul>, Result<Arrived, NotMoved>),
}
/// The same of what the tree asks.
type Planned = (String, To, Result<Value, String>);
type Window = Terminal<CrosstermBackend<BufWriter<Stdout>>>;

/// The eye needs no more pictures than this.
const FRAME: Duration = Duration::from_millis(16);
/// Of the time, drawing takes at most one part in this many while no key is pressed: a code block
/// of thousands of lines is laid out anew with each piece of it.
const SHARE: u32 = 5;
/// How often what moves is drawn while nothing happens.
const TICK: Duration = Duration::from_millis(120);

/// The background and the color of text that the terminal is given while the window is open.
static GIVEN: Mutex<Option<Backdrop>> = Mutex::new(None);

/// Gives the terminal other colors behind its text and for it, or its own again. So nothing stays
/// of another color at the edges, or where it draws before the window does.
fn give(new: Option<Backdrop>) -> io::Result<()> {
    let mut given = GIVEN.lock().unwrap_or_else(PoisonError::into_inner);
    let was = std::mem::replace(&mut *given, new);
    match new {
        _ if was == new => Ok(()),
        Some(b) => put_colors(b),
        None => take_colors(),
    }
}

fn put_colors(b: Backdrop) -> io::Result<()> {
    let hex = |(r, g, b): (u8, u8, u8)| format!("#{r:02x}{g:02x}{b:02x}");
    let mut out = io::stdout();
    write!(
        out,
        "\x1b]11;{}\x1b\\\x1b]10;{}\x1b\\",
        hex(b.ground),
        hex(b.text)
    )?;
    out.flush()
}

fn take_colors() -> io::Result<()> {
    let mut out = io::stdout();
    out.write_all(b"\x1b]111\x1b\\\x1b]110\x1b\\")?;
    out.flush()
}

fn given() -> Option<Backdrop> {
    *GIVEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Makes the terminal the window's.
fn enter() -> io::Result<()> {
    enable_raw_mode()?;
    given().map_or(Ok(()), put_colors)?;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste,
        EnableFocusChange,
        SetCursorStyle::SteadyBlock,
        // Terminals that can't tell Shift-Enter from Enter pass this over.
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    )
}

/// Gives the terminal back as it was.
fn leave() -> io::Result<()> {
    given().map_or(Ok(()), |_| take_colors())?;
    execute!(
        io::stdout(),
        PopKeyboardEnhancementFlags,
        SetCursorStyle::DefaultUserShape,
        DisableFocusChange,
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen,
        Show
    )?;
    disable_raw_mode()
}

/// A window that draws everything the first time.
fn window() -> io::Result<Window> {
    let out = BufWriter::with_capacity(64 << 10, io::stdout());
    Terminal::new(CrosstermBackend::new(out))
}

/// The library takes 1,024 bytes at a time and is told of what is left only once more is typed, so
/// the end of much that comes at once, as from `tmux send-keys`, would wait for the next key.
/// Setting how the terminal works, to what it is, tells it again.
fn read_on() {
    let keys = rustix::stdio::stdin();
    if rustix::io::ioctl_fionread(keys).is_ok_and(|n| n > 0)
        && let Ok(how) = tcgetattr(keys)
    {
        let _ = tcsetattr(keys, OptionalActions::Now, &how);
    }
}

/// The terminal is given back also where this ends with an error.
struct Held;

impl Held {
    fn new() -> io::Result<Self> {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |why| {
            let _ = leave();
            before(why);
        }));
        enter().inspect_err(|_| drop(leave()))?;
        Ok(Self)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = leave();
        // Taking it while a panic ends the program would hide what the panic says.
        if !std::thread::panicking() {
            let _ = std::panic::take_hook();
        }
    }
}

/// The terminal's own colors. Only before the window has the terminal can it be asked, since its
/// answer comes as if it were typed.
fn backdrop() -> Option<Backdrop> {
    let mut ask = QueryOptions::default();
    ask.timeout = Duration::from_millis(300);
    let all = color_palette(ask).ok()?;
    Some(Backdrop {
        ground: all.background.scale_to_8bit(),
        text: all.foreground.scale_to_8bit(),
    })
}

/// `own` says that the window has a background of its own, where the terminal can show one.
fn theme_of(name: &str, own: bool, colorblind: bool, background: Option<Backdrop>) -> Theme {
    if clipboard::set("NO_COLOR") {
        return Theme::plain();
    }
    let depth = std::env::var("COLORTERM").unwrap_or_default();
    let exact = depth.contains("truecolor") || depth.contains("24bit");
    let light = match name {
        "light" => true,
        "dark" => false,
        _ => background.is_some_and(|b| b.is_light()),
    };
    let theme = if light {
        Theme::light(exact)
    } else {
        Theme::dark(exact)
    };
    // One that shows few colors and didn't say what it has may not take another.
    let own = own && (exact || background.is_some() || matches!(name, "dark" | "light"));
    // Colors that were picked by hand may be for another background than the one that was told.
    let theme = match background.filter(|b| b.is_light() == light) {
        _ if own => theme.own(light, exact),
        Some(b) => theme.over(b, exact),
        None => theme,
    };
    if colorblind {
        theme.without_red_and_green(light, exact)
    } else {
        theme
    }
}

/// A session for the desktop app, and the folder of cheaphand that the app is for.
struct ForApp(PathBuf, ShowIt);

impl ForApp {
    /// Shows it there, for which the app may have to be started first, and tells how that went.
    fn in_app(self, then: impl FnOnce(Result<Value, String>) + Send + 'static) {
        tokio::task::spawn_blocking(move || {
            then(show_in_desktop(&self.0, &self.1).map(|()| Value::Null));
        });
    }
}

/// What the window needs besides its screen.
struct App {
    st: Start,
    both: Both,
    /// The tree of sessions and the inbox, which come before the conversation while they are open.
    tree: Planner,
    window: Window,
    said: Said,
    from: Instant,
    /// The connections, and the machine that the window is on; this one has no name.
    fleet: Fleet,
    on: String,
    machines: Machines,
    /// Whether the machine that the window is on can be asked, and ever could.
    there: bool,
    was_there: bool,
    /// Requests that wait for the connection.
    held: Vec<(Who, Ask)>,
    asked: Vec<To>,
    answers: mpsc::UnboundedSender<Answered>,
    plans: mpsc::UnboundedSender<Planned>,
    hauls: mpsc::UnboundedSender<Hauled>,
    /// Stops the session that is on its way to another machine.
    stop: Stop,
    notices: u64,
    titled: String,
    leaving: Option<Leaving>,
    /// The kind of chat whose prompt is to be written in the user's editor.
    writes: Option<String>,
    status: Status,
    /// The terminal's own colors, where it was asked and told them.
    background: Option<Backdrop>,
}

/// The name that the first machine has among the others.
fn name_of(place: &Place) -> String {
    match place {
        Place::Host(h) => h.to_string(),
        p => p.name(),
    }
}

/// A session to go on with, and the machine that it is on; this one has no name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub machine: String,
    pub session: String,
    /// It is to go on in Copilot CLI, in this folder.
    pub for_cli: Option<String>,
}

/// Shows the window until the user leaves. Gives the session if it is worth going on with.
pub async fn run(mut st: Start) -> Result<Option<Left>, CantShow> {
    let plain = clipboard::set("NO_COLOR");
    let known = plain || (st.own_ground && matches!(st.theme.as_str(), "dark" | "light"));
    let background = if known { None } else { backdrop() };
    let theme = theme_of(&st.theme, st.own_ground, st.colorblind, background);
    give(theme.backdrop())?;
    let mut chat = Chat::new(&st.cwd, &st.user_home, st.opening.clone());
    chat.now = EPOCH;
    chat.host = st.place.name();
    chat.clock = Some(st.clock);
    let said = history_of(&st.home, &mut chat);
    chat.keys_help = help(on_a_mac());
    chat.open(&st.resume);
    if st.lists {
        chat.list_sessions();
    }
    if !st.message.is_empty() {
        chat.typed(&st.message, st.message.len());
        chat.submit(false);
    }
    let on = name_of(&st.place);
    let program = match &st.place {
        Place::Here { program, .. } => program.clone(),
        _ => std::env::current_exe().unwrap_or_default(),
    };
    let log = st.log.as_ref().and_then(|l| l.try_clone().ok());
    let (fleet, told) = Fleet::new(
        st.home.clone(),
        program,
        st.own.clone(),
        log,
        Handle::current(),
    );
    fleet.join(&on, st.place.clone(), st.link.take(), false);
    let held = Held::new()?;
    let window = window()?;
    let (answers, answered) = mpsc::unbounded_channel();
    let (plans, planned) = mpsc::unbounded_channel();
    let (hauls, hauled) = mpsc::unbounded_channel();
    let mut app = App {
        tree: Planner::new(st.opening.env.clone()),
        st,
        both: Both::new(Screen::new(chat, theme)),
        window,
        said,
        from: Instant::now(),
        fleet,
        on,
        machines: Machines::default(),
        there: false,
        was_there: false,
        held: Vec::new(),
        asked: Vec::new(),
        answers,
        plans,
        hauls,
        stop: Stop::default(),
        notices: 0,
        titled: String::new(),
        leaving: None,
        writes: None,
        status: Status::default(),
        background,
    };
    let done = app.turn(told, answered, planned, hauled).await;
    drop(held);
    done?;
    let c = &app.both.main.chat;
    Ok((c.has_talk() && !c.session.is_empty()).then(|| Left {
        machine: app.on.clone(),
        session: c.session.clone(),
        for_cli: (app.leaving == Some(Leaving::Copilot)).then(|| c.cwd.clone()),
    }))
}

/// Whether Copilot CLI is where this terminal finds its programs.
fn has_copilot() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|d| d.join("copilot").is_file())
}

/// Each folder has its own history, also one of the same path on another machine.
fn history_of(home: &Path, chat: &mut Chat) -> Said {
    let whose = match chat.host.as_str() {
        "" => chat.cwd.clone(),
        host => format!("{host}:{}", chat.cwd),
    };
    let (said, history) = Said::open(home, &whose);
    chat.history = History::new(history);
    said
}

impl App {
    async fn turn(
        &mut self,
        mut told: mpsc::UnboundedReceiver<Told>,
        mut answered: mpsc::UnboundedReceiver<Answered>,
        mut planned: mpsc::UnboundedReceiver<Planned>,
        mut hauled: mpsc::UnboundedReceiver<Hauled>,
    ) -> Result<(), CantShow> {
        let mut input = Some(EventStream::new());
        let mut hup = signal(SignalKind::hangup())?;
        let mut term = signal(SignalKind::terminate())?;
        let mut int = signal(SignalKind::interrupt())?;
        let (says, mut tells) = mpsc::unbounded_channel();
        let mut dirty = true;
        let mut drawn = Instant::now() - FRAME;
        let mut pace = FRAME;
        // A key was pressed, and what came right after it.
        let mut pressed = false;
        let mut early = None;
        loop {
            self.set_now();
            self.carry_out()?;
            self.status.look(&self.both.main.chat, &says);
            self.recolor();
            if self.leaving.is_some() {
                break;
            }
            if let Some(name) = self.writes.take() {
                // Nothing else may read the keys meanwhile.
                drop(input.take());
                self.write_prompt(&name).await?;
                input = Some(EventStream::new());
            }
            // An answer to a key shows at once. Of keys that come faster than the eye sees, as in a
            // paste that the terminal doesn't mark as one, not each gets a picture.
            if let Some(i) = input.as_mut().filter(|_| pressed && early.is_none()) {
                early = poll_fn(|cx| match i.poll_next_unpin(cx) {
                    Poll::Ready(e) => Poll::Ready(Some(e)),
                    Poll::Pending => Poll::Ready(None),
                })
                .await;
                if early.is_none() {
                    read_on();
                }
            }
            if dirty && (pressed && early.is_none() || drawn.elapsed() >= pace) {
                let from = Instant::now();
                self.draw()?;
                self.carry_out()?;
                drawn = Instant::now();
                pace = FRAME.max((drawn - from) * (SHARE - 1));
                dirty = false;
                pressed = false;
            }
            let wake = if dirty {
                Some(drawn + pace)
            } else {
                self.next_tick().map(|t| drawn + t)
            };
            let clock = async {
                match wake {
                    Some(at) => sleep_until(at).await,
                    None => pending().await,
                }
            };
            let keys = async {
                match (early.take(), &mut input) {
                    (Some(e), _) => e,
                    (None, Some(i)) => i.next().await,
                    (None, None) => pending().await,
                }
            };
            tokio::select! {
                biased;
                e = keys => {
                    self.set_now();
                    let Some(e) = e else { break };
                    let act = self.input(e?);
                    pressed = true;
                    if matches!(act, Act::Suspend | Act::Edit) {
                        // Nothing else may read the keys meanwhile.
                        drop(input.take());
                        self.aside(act).await?;
                        input = Some(EventStream::new());
                        // Ctrl-C in the editor was for the editor.
                        int = signal(SignalKind::interrupt())?;
                    } else if act == Act::Picture {
                        self.picture();
                    } else if act == Act::Repaint {
                        self.repaint()?;
                    }
                }
                Some(t) = told.recv() => {
                    // A question counts from now, and the last thing may have happened long ago.
                    self.set_now();
                    self.told(t)?;
                    // Much comes at once while an answer is written.
                    while let Ok(t) = told.try_recv() {
                        self.told(t)?;
                    }
                }
                Some((who, of, ask, answer)) = answered.recv() => {
                    // What an old connection didn't answer was asked again.
                    if self.there && of == self.on {
                        let settings = matches!(ask, Ask::Settings { .. } | Ask::Set { .. });
                        if let Ok(v) = &answer
                            && settings
                            && of.is_empty()
                        {
                            self.machines.follow(&self.fleet, v, None);
                        }
                        self.both.answered(who, ask, answer);
                    }
                }
                Some((of, to, answer)) = planned.recv() => {
                    if self.there && of == self.on {
                        self.tree.answered(to, answer);
                    }
                }
                Some(h) = hauled.recv() => self.hauled(h),
                Some(line) = tells.recv() => self.both.main.status = self.status.done(line),
                _ = hup.recv() => break,
                _ = term.recv() => self.leaving = Some(Leaving::Close),
                _ = int.recv() => self.leaving = Some(Leaving::Close),
                () = clock => {}
            }
            dirty = true;
        }
        if matches!(self.leaving, Some(Leaving::Close | Leaving::Copilot)) {
            let session = self.both.main.chat.session.clone();
            let c = self.fleet.client(&self.on);
            if let Some(c) = c.filter(|_| !session.is_empty()) {
                // The server ends it whether or not this waits, but it has to hear of it.
                let most = Duration::from_millis(if c.far().is_some() { 2000 } else { 500 });
                let _ = tokio::time::timeout(most, c.close(&session)).await;
            }
        }
        self.fleet.end().await;
        Ok(())
    }

    fn set_now(&mut self) {
        let now = EPOCH + self.from.elapsed().as_millis() as u64;
        self.both.set_now(now);
        self.tree.set_now(now);
    }

    /// Where the keys go.
    fn front(&mut self) -> &mut Screen {
        match self.tree.front() {
            Some(s) => s,
            None => self.both.front(),
        }
    }

    /// Takes in what a machine, or the way to it, has to tell.
    fn told(&mut self, t: Told) -> Result<(), CantShow> {
        let Told { machine, news } = t;
        self.machines.news(&machine, &news);
        if let Some(what) = self.machines.says.take()
            && machine != self.on
        {
            self.both.main.chat.flash(what);
        }
        if let Some(what) = self.machines.came.take()
            && machine != self.on
        {
            self.both.main.chat.note(what);
        }
        if machine != self.on {
            return Ok(());
        }
        let first = self.is_first();
        let c = &mut self.both.main.chat;
        match news {
            News::Up(home) => {
                // One that the command line named has it from there.
                if !home.is_empty() && !first {
                    c.home = home;
                }
                c.cut = None;
                self.there = true;
                self.was_there = true;
                for (who, a) in std::mem::take(&mut self.held) {
                    self.send(who, a);
                }
                for to in std::mem::take(&mut self.asked) {
                    self.plan(to);
                }
            }
            News::Happened(session, h) => {
                if !self.tree.happened(&session, &h) {
                    self.both.happened(&session, h);
                }
            }
            News::Cut(why, door) => {
                c.cut = why.map(|w| {
                    if door {
                        format!("{w} /machine {} lets you sign in", self.on)
                    } else {
                        w
                    }
                });
            }
            News::Says(what) => c.note(what),
            News::Lost => {
                self.there = false;
                self.held.clear();
                self.asked.clear();
                self.both.renew();
                self.tree.renew();
            }
            // Without its first machine the window has nothing to show. Once it had one, a draft may
            // be in it, and the machine is tried again.
            News::Away(why) | News::Stuck(_, why) if !self.was_there && first => {
                return Err(CantShow::Away(why));
            }
            News::Away(why) | News::Stuck(_, why) => {
                self.there = false;
                c.cut = Some(why);
            }
            News::Joining => {
                if self.was_there && !self.there && !self.on.is_empty() && c.cut.is_none() {
                    c.cut = Some(String::new());
                }
            }
            News::Known(_) | News::Doing(_) | News::Asks(_) => {}
        }
        Ok(())
    }

    /// Whether the window is on the machine that it began on.
    fn is_first(&self) -> bool {
        self.on == name_of(&self.st.place)
    }

    /// Goes to a session on another machine, or begins one there.
    fn go(&mut self, host: &str, session: &str, cwd: &str) {
        let to = if host == HERE { "" } else { host };
        if !self.fleet.has(to) {
            let why = format!("{} isn't on the list of machines any more.", short(to));
            return self.both.main.chat.flash(why);
        }
        let old = &mut self.both.main.chat;
        if !old.session.is_empty() && self.there {
            // Without anybody watching it finishes its turn.
            let left = json!({"session": old.session});
            drop(self.fleet.call(&self.on, "session.leave", left));
        }
        let home = match self.machines.home(to) {
            Some(h) if !to.is_empty() => h.to_owned(),
            _ => self.st.user_home.clone(),
        };
        let mut opening = OpenSession::default();
        if to.is_empty() {
            opening.env.clone_from(&self.st.opening.env);
        }
        self.tree = Planner::new(opening.env.clone());
        self.asked.clear();
        let mut chat = Chat::new(cwd, &home, opening);
        chat.host = short(to);
        chat.now = old.now;
        chat.settings = old.settings.clone();
        chat.clock = Some(self.st.clock);
        chat.keys_help = help(on_a_mac());
        self.said = history_of(&self.st.home, &mut chat);
        chat.go_on_telling(old);
        chat.open(session);
        to.clone_into(&mut self.on);
        self.there = self.fleet.client(to).is_some() && self.machines.why(to).is_none();
        self.was_there = true;
        self.held.clear();
        if !self.there {
            chat.cut = Some(self.machines.why(to).unwrap_or_default().to_owned());
        }
        let text = self.both.main.chat.message().into_owned();
        self.both = Both::new(Screen::new(chat, self.both.main.theme));
        self.both.main.fill(&text);
    }

    /// Moves a session, or finds out what that would mean.
    fn carry(&mut self, w: CarryWish) {
        if !matches!(self.st.place, Place::Here { .. }) {
            let on = self.st.place.name();
            let why = format!(
                "This window is for {on} alone. Start cheaphand without --host to have several machines in it, and move the session there."
            );
            return self.both.main.chat.note(why);
        }
        let (f, back, on) = (self.fleet.clone(), self.hauls.clone(), self.on.clone());
        match w {
            CarryWish::Where { session, words } => {
                let all = self.machines.targets(&on);
                self.both.main.chat.targets_are(&session, &words, &all);
            }
            CarryWish::Weigh { take, to } => {
                tokio::spawn(async move {
                    let h = f.weigh(&on, &to, take).await.map_err(|e| e.message);
                    let _ = back.send(Hauled::Weighed(Box::new(h)));
                });
            }
            CarryWish::Go(h) => {
                let stop = Stop::default();
                self.stop = stop.clone();
                tokio::spawn(async move {
                    let legs = back.clone();
                    let tell = move |l| {
                        let _ = legs.send(Hauled::Leg(l));
                    };
                    let r = f.carry((*h).clone(), stop, tell).await;
                    let _ = back.send(Hauled::Done(h, r));
                });
            }
            CarryWish::Stop => self.stop.press(),
        }
    }

    fn hauled(&mut self, h: Hauled) {
        let c = &mut self.both.main.chat;
        match h {
            Hauled::Weighed(h) => c.weighed(*h),
            Hauled::Leg(l) => c.leg(&l),
            Hauled::Done(h, r) => {
                let (r, cwd) = match r {
                    Ok(a) => (Ok(a.notes), a.cwd),
                    Err(NotMoved::Stopped) => (Err(None), String::new()),
                    Err(NotMoved::Failed(why)) => (Err(Some(why)), String::new()),
                };
                if let Some(said) = c.carried(r) {
                    // Whoever was in it goes along.
                    let host = if h.to.is_empty() { HERE } else { &h.to };
                    self.go(host, &h.take.session, &cwd);
                    self.both.main.chat.say_later(said);
                }
            }
        }
    }

    /// Does what is wanted of the other machines.
    fn with_machines(&mut self, w: MachineWish) {
        if !matches!(self.st.place, Place::Here { .. }) {
            let on = self.st.place.name();
            let why = format!(
                "This window is for {on} alone. Start cheaphand without --host to have several machines in it."
            );
            return self.both.main.chat.note(why);
        }
        let menu = match w {
            MachineWish::Show(n) if n.is_empty() => {
                let home = Path::new(&self.st.user_home);
                Some(self.machines.menu(&self.on, home))
            }
            MachineWish::Show(n) if self.machines.has(&n) => self.machines.menu_of(&n),
            MachineWish::Show(n) | MachineWish::Add(n) => {
                if n.parse::<cheaphand_client::Host>().is_err() || n.contains([',', ' ']) {
                    let why = format!(
                        "{n:?} names no machine. Write it as ssh takes it, such as user@box."
                    );
                    return self.both.main.chat.error(why);
                }
                self.change_list(&n, true);
                self.both
                    .main
                    .chat
                    .flash(format!("Connecting to {}…", short(&n)));
                None
            }
            MachineWish::Remove(n) => {
                if n == self.on {
                    self.go(HERE, "", "");
                }
                self.change_list(&n, false);
                None
            }
            MachineWish::Rename(n) => {
                if n == self.on {
                    self.go(HERE, "", "");
                }
                self.change_list(&n, false);
                self.both.main.fill(&format!("/machine {n}"));
                None
            }
            MachineWish::Begin(n) => {
                let cwd = if n == HERE {
                    self.st.cwd.clone()
                } else {
                    String::new()
                };
                self.go(&n, "", &cwd);
                None
            }
            MachineWish::Reach(n) => {
                self.machines.want(&n);
                self.fleet.again(&n);
                None
            }
            MachineWish::Mend(n) => {
                self.machines.want(&n);
                self.fleet.mend(&n);
                None
            }
        };
        if menu.is_some() {
            self.both.main.chat.menu = menu;
        }
    }

    fn change_list(&mut self, name: &str, on: bool) {
        let change = self.machines.list_with(name, on);
        // It holds at once, so that ssh may ask now for the one that is new.
        let as_set = json!({"settings": [change]});
        self.machines
            .follow(&self.fleet, &as_set, on.then_some(name));
        let answer = self.fleet.call("", "settings.set", change);
        tokio::spawn(async move { drop(answer.await) });
    }

    /// Takes on the colors that the settings name by now.
    fn recolor(&mut self) {
        let c = &self.both.main.chat;
        let (name, colorblind) = (c.setting("theme"), c.setting("colorblind") == "true");
        let own = c.setting("background") != "terminal";
        let st = &self.st;
        let same = own == st.own_ground && colorblind == st.colorblind;
        if name.is_empty() || (name == st.theme && same) {
            return;
        }
        // Where the terminal wasn't asked, the colors stay as they are.
        if name == "auto" && self.background.is_none() && self.st.theme != "auto" {
            self.background = Some(Backdrop::usual(self.st.theme == "light"));
        }
        name.clone_into(&mut self.st.theme);
        self.st.colorblind = colorblind;
        self.st.own_ground = own;
        let theme = theme_of(&self.st.theme, own, colorblind, self.background);
        // One that takes no other colors has the ones it had.
        let _ = give(theme.backdrop());
        self.both.recolor(&theme);
        self.tree.recolor(&theme);
    }

    /// How soon the window changes by itself, if it does.
    fn next_tick(&self) -> Option<Duration> {
        let c = &self.both.main.chat;
        if self.both.main.creeping() {
            return Some(Duration::from_millis(60));
        }
        let starts = !c.ready && !c.ended && !c.session.is_empty();
        let moves = self.both.is_moving()
            || self.tree.is_moving()
            || c.busy
            || starts
            || c.compacting
            || c.runs_own();
        (moves || c.flashed().is_some() || c.warned()).then_some(TICK)
    }

    fn input(&mut self, e: Event) -> Act {
        if self.machines.asks() {
            match e {
                Event::Key(k) => self.machines.key(&self.fleet, k),
                Event::Paste(t) => self.machines.paste(&t),
                _ => {}
            }
            return Act::Nothing;
        }
        match e {
            Event::Key(k) if self.tree.is_open() => return self.tree.key(k),
            Event::Mouse(m) if self.tree.is_open() => self.tree.mouse(m),
            Event::Paste(t) if self.tree.is_open() => self.tree.paste(&t),
            Event::Key(k) => return self.both.key(k),
            Event::Mouse(m) => self.both.mouse(m),
            // All that some terminals send for Command-V where a picture was copied.
            Event::Paste(t) if t.is_empty() => return Act::Picture,
            Event::Paste(t) => self.both.front().paste(&t),
            Event::FocusGained => self.both.main.chat.look(true),
            Event::FocusLost => self.both.main.chat.look(false),
            Event::Resize(..) => {}
        }
        Act::Nothing
    }

    fn draw(&mut self) -> io::Result<()> {
        let c = &self.both.main.chat;
        let folder = c.folder_name();
        let title = if c.title.is_empty() {
            format!("cheaphand: {folder}")
        } else {
            format!("{} ({folder})", cheaphand_text::one_line(&c.title))
        };
        queue!(self.window.backend_mut(), BeginSynchronizedUpdate)?;
        if title != self.titled {
            let shown: String = title.chars().filter(|c| !c.is_control()).collect();
            queue!(self.window.backend_mut(), SetTitle(shown))?;
            self.titled = title;
        }
        let (screen, machines, tree) = (&mut self.both, &self.machines, &mut self.tree);
        screen.main.waiting = tree.waiting();
        self.window.draw(|f| {
            let mut at = if tree.is_open() {
                tree.draw(f.buffer_mut(), &screen.main.theme)
            } else {
                screen.draw(f.buffer_mut())
            };
            if machines.asks() {
                at = machines.draw(f.buffer_mut(), &screen.main.theme);
            }
            screen.main.theme.fill(f.buffer_mut());
            if let Some(at) = at {
                f.set_cursor_position(at);
            }
        })?;
        queue!(self.window.backend_mut(), EndSynchronizedUpdate)?;
        io::Write::flush(self.window.backend_mut())
    }

    /// Does what the screen wants done.
    fn carry_out(&mut self) -> io::Result<()> {
        for (who, e) in self.both.effects() {
            match e {
                Effect::Ask(a) => self.send(who, a),
                Effect::Copy(text) => {
                    if !clipboard::put(&text)? {
                        let text = "Sent to the terminal, which may not allow copying.";
                        self.both.main.chat.flash(text);
                    }
                }
                Effect::Notify(n) => {
                    self.notices += 1;
                    notify::send(&self.both.main.chat, &n, self.notices)?;
                }
                Effect::Remember(text) => {
                    // A history that can't be written is no reason to stop.
                    let _ = self.said.add(&text);
                }
                Effect::Leave(Leaving::Copilot) if !has_copilot() => {
                    let why = "There is no `copilot` on this terminal's PATH. ";
                    self.both.main.chat.copy_for_cli(why);
                }
                Effect::Leave(how) => self.leaving = Some(how),
                Effect::Elsewhere { host, session, cwd } => self.go(&host, &session, &cwd),
                Effect::Machine(w) => self.with_machines(w),
                Effect::Carry(w) => self.carry(w),
                Effect::KindPrompt(name) => self.writes = Some(name),
                Effect::Draft(_)
                | Effect::Put { .. }
                | Effect::Beside(_)
                | Effect::Pull(_)
                | Effect::PullChanges
                | Effect::Review(_)
                | Effect::Agent { .. }
                | Effect::Pair => {}
                Effect::Intents(w) => {
                    let by = self.both.front().chat.session.clone();
                    self.tree.wish(w, &by);
                }
                Effect::Inbox => self.tree.open_inbox(),
                Effect::App { link, says } => {
                    let opened = open_app(&link);
                    self.both
                        .main
                        .chat
                        .note(opened.map_or_else(|why| why, |()| says));
                }
            }
        }
        for w in self.tree.wants(&mut self.both) {
            match w {
                Want::Ask(to) => self.plan(to),
                Want::Say(text, false) => self.both.main.chat.flash(text),
                Want::Say(text, true) => self.both.main.chat.error(text),
                Want::Copy(text) => {
                    if !clipboard::put(&text)? {
                        let text = "Sent to the terminal, which may not allow copying.";
                        self.tree.say(text);
                    }
                }
            }
        }
        Ok(())
    }

    /// Asks what the tree wants to know or have done.
    fn plan(&mut self, to: To) {
        if !self.there {
            return self.asked.push(to);
        }
        if let To::Talk(_, a) = &to
            && let Some(show) = self.for_app(a)
        {
            let (back, on) = (self.plans.clone(), self.on.clone());
            return show.in_app(move |r| drop(back.send((on, to, r))));
        }
        let (method, params) = to.request();
        let answer = self.fleet.call(&self.on, &method, params);
        let (back, on) = (self.plans.clone(), self.on.clone());
        tokio::spawn(async move {
            let answer = answer.await;
            // The tree hears that the server is gone, and sees to it.
            if answer.as_ref().is_err_and(|e| e.code == RpcError::GONE) {
                return;
            }
            let _ = back.send((on, to, answer.map_err(|e| e.message)));
        });
    }

    /// What the desktop app is asked for with this, if it is for that and not for the server.
    fn for_app(&self, a: &Ask) -> Option<ForApp> {
        let Ask::InApp { session, cwd } = a else {
            return None;
        };
        let show = ShowIt {
            session: session.clone(),
            cwd: cwd.clone(),
            machine: self.on.clone(),
        };
        Some(ForApp(self.st.home.clone(), show))
    }

    fn send(&mut self, who: Who, a: Ask) {
        if let Some(show) = self.for_app(&a) {
            let (back, on) = (self.answers.clone(), self.on.clone());
            show.in_app(move |r| drop(back.send((who, on, a, r))));
            return;
        }
        if !self.there {
            return self.held.push((who, a));
        }
        let (method, params) = a.request();
        let answer = self.fleet.call(&self.on, &method, params);
        let answer = async move { answer.await.map_err(|e| e.message) };
        let (back, on) = (self.answers.clone(), self.on.clone());
        if matches!(&a, Ask::Sessions { .. }) {
            let all = self.machines.sessions(&self.fleet, &on, answer);
            tokio::spawn(async move {
                let _ = back.send((who, on, a, all.await));
            });
            return;
        }
        tokio::spawn(async move {
            let _ = back.send((who, on, a, answer.await));
        });
    }

    /// Gives the terminal to the shell or to the user's editor for a while.
    async fn aside(&mut self, act: Act) -> io::Result<()> {
        leave()?;
        if act == Act::Suspend {
            let me = rustix::process::getpid();
            rustix::process::kill_process(me, rustix::process::Signal::TSTP)?;
            // The signal may take a moment to arrive.
            sleep(Duration::from_millis(50)).await;
        } else {
            let text = self.front().chat.message().into_owned();
            match edited(&self.st.home, &text).await {
                Ok(new) => {
                    let front = self.front();
                    front.chat.fill_edited(new.trim_end_matches('\n'));
                    front.take_draft();
                }
                Err(e) => self
                    .front()
                    .chat
                    .error(format!("Nothing came back from your editor: {e}.")),
            }
        }
        enter()?;
        self.repaint()
    }

    /// Lets the user write the prompt of a kind of chat in their editor.
    async fn write_prompt(&mut self, name: &str) -> io::Result<()> {
        let was = self.both.front().chat.kind(name);
        let was = was.map(|k| k.prompt.trim().to_owned()).unwrap_or_default();
        leave()?;
        let now = edited(&self.st.home, &was).await;
        let chat = &mut self.both.front().chat;
        match now.map(|t| t.trim().to_owned()) {
            Ok(new) if new == was => chat.flash("It is as it was."),
            // Without any it is as it comes.
            Ok(new) => {
                let new = Some(new.as_str()).filter(|t| !t.is_empty());
                chat.set_kind(name, "prompt", new, Some(name));
            }
            Err(e) => chat.error(format!("Your editor can't be opened: {e}.")),
        }
        enter()?;
        self.repaint()
    }

    /// Draws everything anew. The library's own way of it asks the terminal where the cursor is,
    /// and that answer would go to whoever reads the keys.
    fn repaint(&mut self) -> io::Result<()> {
        execute!(io::stdout(), Clear(ClearType::All))?;
        self.window = window()?;
        Ok(())
    }

    fn picture(&mut self) {
        let files = clipboard::files();
        if files.is_empty() {
            return self.front().chat.flash(clipboard::no_files());
        }
        self.front().paste_files(&files);
    }
}

/// Lets the user change `text` in the editor that the environment names.
async fn edited(home: &Path, text: &str) -> io::Result<String> {
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "vi".to_owned());
    let at = home.join(format!("message-{}.md", std::process::id()));
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&at)?;
        f.write_all(text.as_bytes())?;
    }
    // The keys that end a program are for the editor, and reach this one too while it runs.
    let _quiet = [SignalKind::interrupt(), SignalKind::quit()].map(signal);
    // The variable may hold arguments, such as `code --wait`.
    let ran = Command::new("sh")
        .args(["-c", &format!("{editor} \"$1\""), "sh"])
        .arg(&at)
        .status()
        .await;
    let new = std::fs::read_to_string(&at);
    let _ = std::fs::remove_file(&at);
    let status = ran?;
    if status.success() {
        new
    } else {
        Err(io::Error::other(format!("{editor} ended with {status}")))
    }
}
