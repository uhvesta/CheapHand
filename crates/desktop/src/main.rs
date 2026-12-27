//! `cheaphand-desktop`: the window, on the server of this machine or of another one.

use std::cell::OnceCell;
use std::fs;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

use cheaphand_client::{Place, listen};
use cheaphand_desktop::desk::{Action, Desk};
use cheaphand_desktop::live::{Chore, LiveDesktop, LiveServer};
use cheaphand_desktop::look::{Assets, fonts};
use cheaphand_desktop::shell::{
    CloseWindow, Find, GoTo, NewSession, OpenFolder, Quit, Settings, Shell, ToggleSessions,
    ToggleTerminal, bind_keys,
};
use cheaphand_desktop::start::{
    Asked, Spot, environment, find_program, first_folder, home_dir, open_log, read_args, user_home,
};
use cheaphand_desktop::world::World;
use cheaphand_protocol::{OpenSession, VERSION};
use gpui_kit::{
    App, AppContext as _, Bounds, ClipboardItem, Menu, MenuItem, OsAction, Pixels,
    SystemNotification, TitlebarOptions, Window, WindowBounds, WindowOptions, point, px, size,
};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::unbounded_channel;

const NAME: &str = "cheaphand";
const ID: &str = "dev.cheaphand.desktop";

fn main() -> ExitCode {
    // The name of a folder may be none that can be written here, and then there is none.
    let words = std::env::args_os().skip(1);
    let words = words.map(|w| w.to_string_lossy().into_owned());
    let asked = match read_args(words) {
        Ok(a) => a,
        Err(why) => {
            eprintln!("cheaphand-desktop: {why}.");
            eprintln!("usage: cheaphand-desktop [--host MACHINE] [--session ID] [FOLDER]");
            return ExitCode::from(2);
        }
    };
    if asked.version {
        println!("cheaphand-desktop {VERSION}");
        return ExitCode::SUCCESS;
    }
    match run(&asked) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("cheaphand-desktop: {why}.");
            ExitCode::FAILURE
        }
    }
}

fn run(asked: &Asked) -> Result<(), String> {
    let env = environment();
    let home = home_dir(&env);
    fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    let program = find_program(&env);
    let (place, cwd) = if asked.host.is_empty() {
        let missing = "The cheaphand program isn't here. Put it on the PATH, or beside this one";
        let place = Place::Here {
            home: home.clone(),
            program: program.clone().ok_or(missing)?,
        };
        (place, first_folder(&asked.cwd, &env)?)
    } else {
        let host: cheaphand_client::Host = asked.host.parse().map_err(|e| format!("{e}"))?;
        let cwd = if asked.cwd.is_empty() {
            host.folder.clone()
        } else {
            asked.cwd.clone()
        };
        (Place::Host(host), cwd)
    };
    let user_home = user_home(&env);
    let opening = OpenSession {
        // Another machine has an environment of its own.
        env: if asked.host.is_empty() {
            env.into_iter().collect()
        } else {
            OpenSession::default().env
        },
        ..OpenSession::default()
    };
    let mut desk = Desk::new(&cwd, &user_home, opening);
    desk.begin_with(&asked.session);
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    let handle = runtime.handle().clone();
    let (chores, mut todo) = unbounded_channel();
    // The sessions of this folder aren't in a window on another machine alone.
    if asked.host.is_empty() {
        let shows = chores.clone();
        listen(&home, move |s| drop(shows.send(Chore::Show(s))));
    }
    let server = Arc::new(LiveServer::new(
        place,
        &home,
        program.unwrap_or_default(),
        &user_home,
        open_log(&home).ok(),
        &handle,
    ));
    let world = World {
        server: server.clone(),
        desktop: Arc::new(LiveDesktop::new(&home, chores)),
    };

    gpui_kit::application().with_assets(Assets).run(move |cx| {
        gpui_kit::base::init(cx);
        cx.set_app_identity(ID, NAME);
        if let Err(e) = cx.text_system().add_fonts(fonts()) {
            eprintln!("cheaphand-desktop: {e}");
        }
        bind_keys(cx);
        menus(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.on_app_quit(move |_| server.end()).detach();

        let spot = Spot::load(&home);
        let options = options(spot, cx);
        cx.spawn(async move |cx| {
            let shell = Rc::new(OnceCell::new());
            let made = shell.clone();
            let opened = cx.update(|cx| {
                cx.open_window(options, move |window, cx| {
                    let s = cx.new(|cx| Shell::new(desk, world, &handle, window, cx));
                    let _ = made.set(s.clone());
                    window.on_window_should_close(cx, move |window, _| {
                        // That it stands elsewhere next time is no reason to stay open.
                        let _ = spot_of(window).save(&home);
                        true
                    });
                    cx.new(|cx| gpui_kit::base::Root::new(s, window, cx))
                })
            });
            let window = match opened.await {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("cheaphand-desktop: There is no window: {e}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            let Some(shell) = shell.get().cloned() else {
                return;
            };
            let come = Rc::new(move |a: Action, cx: &mut App| {
                cx.activate(true);
                let _ = window.update(cx, |_, window, cx| {
                    window.activate_window();
                    shell.update(cx, |s, cx| s.send(a, window, cx));
                });
            });
            let front = come.clone();
            cx.update(|cx| {
                cx.on_system_notification_response(move |r, cx| {
                    if let Ok(talk) = r.tag.parse() {
                        front(Action::Front(talk), cx);
                    }
                });
                cx.activate(true);
            });
            while let Some(chore) = todo.recv().await {
                cx.update(|cx| match chore {
                    Chore::Show(s) => come(Action::Show(s), cx),
                    Chore::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                    Chore::Notify(talk, n) => cx.show_system_notification(SystemNotification {
                        tag: talk.to_string().into(),
                        title: n.title.into(),
                        body: n.body.into(),
                        actions: Vec::new(),
                    }),
                });
            }
        })
        .detach();
    });
    runtime.shutdown_background();
    Ok(())
}

fn menus(cx: &App) {
    use gpui_kit::base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    cx.set_menus([
        Menu::new(NAME).items([
            MenuItem::action("Settings…", Settings),
            MenuItem::separator(),
            MenuItem::action("Quit cheaphand", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Session", NewSession),
            MenuItem::action("Open Folder…", OpenFolder),
            MenuItem::separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find…", Find),
        ]),
        Menu::new("View").items([
            MenuItem::action("Go to Session…", GoTo),
            MenuItem::action("Sessions", ToggleSessions),
            MenuItem::action("Terminal", ToggleTerminal),
        ]),
    ]);
}

/// How the window opens: where it was, if that is still on a screen, and else in the middle.
fn options(spot: Option<Spot>, cx: &App) -> WindowOptions {
    let bounds = |s: Spot| Bounds::new(point(px(s.x), px(s.y)), size(px(s.width), px(s.height)));
    let seen = |s: &Spot| {
        let b = bounds(*s);
        cx.displays().iter().any(|d| d.bounds().intersects(&b))
    };
    let whole = Bounds::centered(None, size(px(1280.), px(820.)), cx);
    let bounds = match spot.filter(seen) {
        Some(s) if s.large => WindowBounds::Maximized(bounds(s)),
        Some(s) => WindowBounds::Windowed(bounds(s)),
        None => WindowBounds::Windowed(whole),
    };
    let mac = cfg!(target_os = "macos");
    WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(560.), px(400.))),
        // On a Mac the window draws its bar itself, around the three buttons.
        titlebar: Some(TitlebarOptions {
            title: Some(NAME.into()),
            appears_transparent: mac,
            traffic_light_position: Some(point(px(18.), px(18.))),
        }),
        app_owns_titlebar_drag: mac,
        app_id: Some(ID.into()),
        ..WindowOptions::default()
    }
}

fn spot_of(window: &Window) -> Spot {
    let (b, large) = match window.window_bounds() {
        WindowBounds::Windowed(b) => (b, false),
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
    };
    let n = |p: Pixels| f32::from(p);
    Spot {
        x: n(b.origin.x),
        y: n(b.origin.y),
        width: n(b.size.width),
        height: n(b.size.height),
        large,
    }
}
