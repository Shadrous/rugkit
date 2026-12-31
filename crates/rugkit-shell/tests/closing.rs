//! `App::closing` in a real window, closed by the app and quit from outside as the Dock
//! or the taskbar does.
//!
//! It opens windows, so it only runs when asked:
//! `RUGKIT_WINDOW_TESTS=1 cargo test -p rugkit-shell --test closing`.

#[cfg(not(any(target_os = "macos", windows)))]
fn main() {}

#[cfg(any(target_os = "macos", windows))]
fn main() {
    if let Ok(how) = std::env::var("RUGKIT_CLOSING_CHILD") {
        window::open(how == "command");
    } else if std::env::var_os("RUGKIT_WINDOW_TESTS").is_some() {
        for how in ["command", "quit"] {
            let said = window::close(how);
            assert_eq!(said, ["drawn", "closing"], "closed by {how}");
            println!("closing by {how}: ok");
        }
    } else {
        println!("skipped: set RUGKIT_WINDOW_TESTS=1 to open windows");
    }
}

#[cfg(any(target_os = "macos", windows))]
mod window {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    use rugkit_render::{Color, Painter, Size};
    use rugkit_shell::{App, FrameInfo, WindowCommand, WindowOptions};

    struct Closes {
        by_itself: bool,
        drawn: bool,
    }

    impl App for Closes {
        fn draw(&mut self, painter: &mut Painter<'_>, _: &FrameInfo) {
            painter.set_clear_color(Color::WHITE);
        }

        fn wants_frame(&self) -> bool {
            !self.drawn
        }

        fn frame_presented(&mut self, _: &FrameInfo) {
            if !std::mem::replace(&mut self.drawn, true) {
                println!("drawn");
            }
        }

        fn take_commands(&mut self) -> Vec<WindowCommand> {
            if self.by_itself && self.drawn {
                vec![WindowCommand::CloseWindow]
            } else {
                Vec::new()
            }
        }

        fn closing(&mut self) {
            println!("closing");
        }
    }

    pub fn open(by_itself: bool) {
        let options = WindowOptions {
            title: "rugkit closing test".into(),
            size: Size::new(240.0, 160.0),
            ..Default::default()
        };
        let app = Closes {
            by_itself,
            drawn: false,
        };
        rugkit_shell::run(options, app).expect("window");
    }

    /// Opens a window in a process of its own, closes it and returns what it printed.
    pub fn close(how: &str) -> Vec<String> {
        let mut child = Command::new(std::env::current_exe().expect("own path"))
            .env("RUGKIT_CLOSING_CHILD", how)
            .stdout(Stdio::piped())
            .spawn()
            .expect("start");
        let pid = child.id();
        let out = BufReader::new(child.stdout.take().expect("stdout"));
        let mut said = Vec::new();
        for line in out.lines() {
            said.push(line.expect("line"));
            if how == "quit" && said.len() == 1 {
                quit(pid);
            }
        }
        assert!(child.wait().expect("exit").success());
        said
    }

    #[cfg(target_os = "macos")]
    fn quit(pid: u32) {
        use objc2_app_kit::NSRunningApplication;
        let pid = pid.cast_signed();
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid);
        assert!(app.expect("running").terminate());
    }

    /// Without `/F`, taskkill asks the window to close.
    #[cfg(windows)]
    fn quit(pid: u32) {
        let asked = Command::new("taskkill")
            .args(["/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .status();
        assert!(asked.expect("taskkill").success());
    }
}
