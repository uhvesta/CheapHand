//! Runs the window: waits for keys, for the server and for the clock, and draws what changed.

use std::future::pending;
use std::io::{self, BufWriter, Stdout, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use cheaphand_client::{Client, Events, NoServer, Own, Place, Said, join};
use cheaphand_protocol::OpenSession;
use cheaphand_view::{Ask, Chat, Effect, History, Leaving};
use crossterm::cursor::Show;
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
use serde_json::Value;
use terminal_colorsaurus::{QueryOptions, ThemeMode, theme_mode};
use thiserror::Error;
use tokio::process::Command;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep, sleep_until};

use crate::both::{Both, Who};
use crate::keys::{Act, HELP};
use crate::screen::Screen;
use crate::status::Status;
use crate::theme::Theme;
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
    /// The first message, or empty. It may be a slash command.
    pub message: String,
    /// `dark` or `light`; anything else goes by the terminal's background.
    pub theme: String,
    /// Blue and orange in place of green and red.
    pub colorblind: bool,
}

#[derive(Debug, Error)]
pub enum CantShow {
    #[error(transparent)]
    Server(#[from] NoServer),
    #[error("The server keeps ending. Run `cheaphand serve` to see why.")]
    Unsteady,
    #[error("The terminal can't be used: {0}.")]
    Terminal(#[from] io::Error),
}

type Window = Terminal<CrosstermBackend<BufWriter<Stdout>>>;
type Reaching = Pin<Box<dyn Future<Output = Result<(Client, Events), NoServer>> + Send>>;

/// The eye needs no more pictures than this.
const FRAME: Duration = Duration::from_millis(16);
/// How often what moves is drawn while nothing happens.
const TICK: Duration = Duration::from_millis(120);
/// How long to wait before another machine is tried again.
const AGAIN: Duration = Duration::from_secs(5);
/// How often the server may end within a minute before it isn't started again.
const TRIES: usize = 3;

/// Makes the terminal the window's.
fn enter() -> io::Result<()> {
    enable_raw_mode()?;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste,
        EnableFocusChange,
        // Terminals that can't tell Shift-Enter from Enter pass this over.
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    )
}

/// Gives the terminal back as it was.
fn leave() -> io::Result<()> {
    execute!(
        io::stdout(),
        PopKeyboardEnhancementFlags,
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

/// The terminal is given back also where this ends with an error.
struct Held;

impl Held {
    fn new() -> io::Result<Self> {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |why| {
            let _ = leave();
            before(why);
        }));
        enter()?;
        Ok(Self)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = leave();
        let _ = std::panic::take_hook();
    }
}

/// Whether the terminal's background is light. Only before the window has the terminal can it be
/// asked, since its answer comes as if it were typed.
fn is_light() -> bool {
    let mut ask = QueryOptions::default();
    ask.timeout = Duration::from_millis(300);
    theme_mode(ask).is_ok_and(|m| m == ThemeMode::Light)
}

fn theme_of(name: &str, colorblind: bool, background: Option<bool>) -> Theme {
    if clipboard::set("NO_COLOR") {
        return Theme::plain();
    }
    let depth = std::env::var("COLORTERM").unwrap_or_default();
    let exact = depth.contains("truecolor") || depth.contains("24bit");
    let light = match name {
        "light" => true,
        "dark" => false,
        _ => background.unwrap_or_default(),
    };
    let theme = if light {
        Theme::light(exact)
    } else {
        Theme::dark(exact)
    };
    if colorblind {
        theme.without_red_and_green(light, exact)
    } else {
        theme
    }
}

/// What the window needs besides its screen.
struct App {
    st: Start,
    both: Both,
    window: Window,
    said: Said,
    from: Instant,
    client: Option<Client>,
    /// Requests that wait for the connection.
    held: Vec<(Who, Ask)>,
    answers: mpsc::UnboundedSender<(Who, Ask, Result<Value, String>)>,
    notices: u64,
    pictures: u64,
    titled: String,
    leaving: Option<Leaving>,
    status: Status,
    /// Whether the terminal's background is light, where it was asked.
    background: Option<bool>,
}

/// Shows the window until the user leaves. Gives the session if it is worth going on with.
pub async fn run(mut st: Start) -> Result<Option<String>, CantShow> {
    let plain = clipboard::set("NO_COLOR");
    let known = plain || matches!(st.theme.as_str(), "dark" | "light");
    let background = (!known).then(is_light);
    let theme = theme_of(&st.theme, st.colorblind, background);
    let mut chat = Chat::new(&st.cwd, &st.user_home, st.opening.clone());
    chat.host = st.place.name();
    // Each folder has its own history, also one of the same path on another machine.
    let whose = match chat.host.as_str() {
        "" => st.cwd.clone(),
        host => format!("{host}:{}", st.cwd),
    };
    let (said, history) = Said::open(&st.home, &whose);
    chat.history = History::new(history);
    chat.keys_help = HELP;
    chat.open(&st.resume);
    if !st.message.is_empty() {
        chat.typed(&st.message, st.message.len());
        chat.submit(false);
    }
    let link = st.link.take();
    let held = Held::new()?;
    let window = window()?;
    let (answers, answered) = mpsc::unbounded_channel();
    let mut app = App {
        st,
        both: Both::new(Screen::new(chat, theme)),
        window,
        said,
        from: Instant::now(),
        client: None,
        held: Vec::new(),
        answers,
        notices: 0,
        pictures: 0,
        titled: String::new(),
        leaving: None,
        status: Status::default(),
        background,
    };
    let done = app.turn(link, answered).await;
    drop(held);
    done?;
    let c = &app.both.main.chat;
    Ok((c.has_talk() && !c.session.is_empty()).then(|| c.session.clone()))
}

fn reaching(st: &Start, pause: Duration) -> Reaching {
    let (place, own) = (st.place.clone(), st.own.clone());
    let log = st.log.as_ref().and_then(|l| l.try_clone().ok());
    Box::pin(async move {
        sleep(pause).await;
        join(&place, own, false, log).await
    })
}

/// The wire to another machine was cut, or is there again.
async fn cut_of(cut: &mut Option<watch::Receiver<Option<String>>>) -> Option<String> {
    if let Some(c) = cut
        && c.changed().await.is_ok()
    {
        return c.borrow_and_update().clone();
    }
    pending().await
}

async fn event_of(events: &mut Option<Events>) -> Option<(String, cheaphand_protocol::Happened)> {
    match events {
        Some(e) => e.recv().await,
        None => pending().await,
    }
}

async fn link_of(r: &mut Option<Reaching>) -> Result<(Client, Events), NoServer> {
    match r {
        Some(f) => f.await,
        None => pending().await,
    }
}

impl App {
    async fn turn(
        &mut self,
        first: Option<(Client, Events)>,
        mut answered: mpsc::UnboundedReceiver<(Who, Ask, Result<Value, String>)>,
    ) -> Result<(), CantShow> {
        let mut input = Some(EventStream::new());
        let mut events: Option<Events> = None;
        let mut link: Option<Reaching> = Some(match first {
            Some(l) => Box::pin(async { Ok(l) }),
            None => reaching(&self.st, Duration::ZERO),
        });
        let mut cut = None;
        let mut was_there = false;
        let mut ends: Vec<Instant> = Vec::new();
        let mut hup = signal(SignalKind::hangup())?;
        let mut term = signal(SignalKind::terminate())?;
        let (told, mut tells) = mpsc::unbounded_channel();
        let mut dirty = true;
        let mut drawn = Instant::now() - FRAME;
        loop {
            self.both.set_now(self.from.elapsed().as_millis() as u64);
            self.carry_out()?;
            self.status.look(&self.both.main.chat, &told);
            self.recolor();
            if self.leaving.is_some() {
                break;
            }
            if dirty && drawn.elapsed() >= FRAME {
                self.draw()?;
                self.carry_out()?;
                drawn = Instant::now();
                dirty = false;
            }
            let wake = if dirty {
                Some(drawn + FRAME)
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
                match &mut input {
                    Some(i) => i.next().await,
                    None => pending().await,
                }
            };
            tokio::select! {
                biased;
                e = keys => {
                    self.both.set_now(self.from.elapsed().as_millis() as u64);
                    let Some(e) = e else { break };
                    let act = self.input(e?);
                    // An answer to a key shows at once.
                    drawn = drawn.min(Instant::now() - FRAME);
                    if matches!(act, Act::Suspend | Act::Edit) {
                        // Nothing else may read the keys meanwhile.
                        drop(input.take());
                        self.aside(act).await?;
                        input = Some(EventStream::new());
                    } else if act == Act::Picture {
                        self.picture();
                    } else if act == Act::Repaint {
                        self.repaint()?;
                    }
                }
                e = event_of(&mut events) => {
                    if let Some((session, h)) = e {
                        self.both.happened(&session, h);
                        // Much comes at once while an answer is written.
                        while let Some((s, h)) = events.as_mut().and_then(|e| e.try_recv().ok()) {
                            self.both.happened(&s, h);
                        }
                    } else {
                        ends.retain(|t| t.elapsed() < Duration::from_mins(1));
                        ends.push(Instant::now());
                        if ends.len() > TRIES {
                            return Err(CantShow::Unsteady);
                        }
                        events = None;
                        self.client = None;
                        self.held.clear();
                        self.both.renew();
                        link = Some(reaching(&self.st, Duration::ZERO));
                    }
                }
                Some((who, ask, answer)) = answered.recv() => {
                    // What an old connection didn't answer was asked again.
                    if self.client.is_some() {
                        self.both.answered(who, ask, answer);
                    }
                }
                l = link_of(&mut link) => {
                    let (client, e) = match l {
                        Err(why) if was_there && !self.both.main.chat.host.is_empty() => {
                            self.both.main.chat.cut = Some(why.to_string());
                            link = Some(reaching(&self.st, AGAIN));
                            dirty = true;
                            continue;
                        }
                        l => l?,
                    };
                    link = None;
                    was_there = true;
                    self.both.main.chat.cut = None;
                    cut = client.far().is_some().then(|| client.cut());
                    events = Some(e);
                    self.client = Some(client);
                    for (who, a) in std::mem::take(&mut self.held) {
                        self.send(who, a);
                    }
                }
                why = cut_of(&mut cut) => self.both.main.chat.cut = why,
                Some(line) = tells.recv() => self.both.main.status = self.status.done(line),
                _ = hup.recv() => break,
                _ = term.recv() => self.leaving = Some(Leaving::Close),
                () = clock => {}
            }
            dirty = true;
        }
        if self.leaving == Some(Leaving::Close) {
            let session = self.both.main.chat.session.clone();
            if let Some(c) = self.client.as_ref().filter(|_| !session.is_empty()) {
                // The server ends it whether or not this waits, but it has to hear of it.
                let most = Duration::from_millis(if c.far().is_some() { 2000 } else { 500 });
                let _ = tokio::time::timeout(most, c.close(&session)).await;
            }
        }
        if let Some(c) = self.client.take().filter(|c| c.far().is_some()) {
            c.end().await;
        }
        Ok(())
    }

    /// Takes on the colors that the settings name by now.
    fn recolor(&mut self) {
        let c = &self.both.main.chat;
        let (name, colorblind) = (c.setting("theme"), c.setting("colorblind") == "true");
        if name.is_empty() || (name == self.st.theme && colorblind == self.st.colorblind) {
            return;
        }
        // Where the terminal wasn't asked, the colors stay as they are.
        if name == "auto" && self.background.is_none() && self.st.theme != "auto" {
            self.background = Some(self.st.theme == "light");
        }
        name.clone_into(&mut self.st.theme);
        self.st.colorblind = colorblind;
        let theme = theme_of(&self.st.theme, colorblind, self.background);
        self.both.recolor(&theme);
    }

    /// How soon the window changes by itself, if it does.
    fn next_tick(&self) -> Option<Duration> {
        let c = &self.both.main.chat;
        if self.both.main.creeping() {
            return Some(Duration::from_millis(60));
        }
        let starts = !c.ready && !c.ended && !c.session.is_empty();
        let moves = self.both.is_moving() || c.busy || starts || c.compacting;
        (moves || c.flashed().is_some() || c.warned()).then_some(TICK)
    }

    fn input(&mut self, e: Event) -> Act {
        match e {
            Event::Key(k) => return self.both.key(k),
            Event::Mouse(m) => self.both.mouse(m),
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
        let screen = &mut self.both;
        self.window.draw(|f| {
            if let Some(at) = screen.draw(f.buffer_mut()) {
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
                Effect::Leave(how) => self.leaving = Some(how),
                Effect::Draft(_) | Effect::Beside(_) => {}
            }
        }
        Ok(())
    }

    fn send(&mut self, who: Who, a: Ask) {
        let Some(c) = &self.client else {
            return self.held.push((who, a));
        };
        let (method, params) = a.request();
        let answer = c.call(&method, params);
        let back = self.answers.clone();
        tokio::spawn(async move {
            let r = answer.await.map_err(|e| e.message);
            let _ = back.send((who, a, r));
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
            let text = self.both.front().editor.text().to_owned();
            match edited(&self.st.home, &text).await {
                Ok(new) => {
                    self.both.front().editor.set(new.trim_end_matches('\n'));
                    self.both.front().typed();
                }
                Err(e) => self
                    .both
                    .front()
                    .chat
                    .error(format!("Your editor can't be opened: {e}.")),
            }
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
        self.pictures += 1;
        match clipboard::picture(self.pictures) {
            Some(path) => self.both.front().paste(&path.display().to_string()),
            None => self
                .both
                .front()
                .chat
                .flash("There is no picture on the clipboard."),
        }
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
