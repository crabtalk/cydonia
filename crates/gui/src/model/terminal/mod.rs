#[cfg(unix)]
use crate::model::{host::Host, machines};
use crate::model::{project::Machine, terminal::process::Process};
#[cfg(unix)]
use anyhow::Context as _;
use bezel::gpui::{App, Context, EventEmitter, Task};
#[cfg(unix)]
use cupola::{client::ssh::Control, services::exec};
use futures::{StreamExt, channel::mpsc};
use portable_pty::{CommandBuilder, PtySize};
use protocol::{agent::Interactive, session::Standing};
use runtime::agent::path;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use terminal::emulator::{Emulator, HOLD_TIMEOUT};

const FEED_LIMIT: usize = 256 * 1024;

/// How long output that has arrived waits for the rest of its write before it
/// is fed. A program redrawing a region writes it in several calls, moving and
/// hiding the cursor across them; a frame drawn between two shows the cursor
/// mid-redraw.
const INPUT_DELAY: Duration = Duration::from_millis(3);
/// What `ssh` exits with when its connection fails or ends under it.
#[cfg(unix)]
const SSH_FAILED: u32 = 255;

pub mod process;

pub struct Buffer {
    pub directory: PathBuf,
    pub emulator: Emulator,
    pub state: State,
    /// The title last announced with [`Titled`].
    title: Option<String>,
    /// The machine whose ssh connection the program runs over, by its name;
    /// `None` for a program on this machine.
    over: Option<String>,
    shell: Option<Process>,
    hold: Option<Task<()>>,
    _pump: Option<Task<()>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Exited {
        success: bool,
        code: u32,
    },
    Failed(String),
    Stopped,
    /// The connection the program ran over ended, and the program with it.
    Lost,
}

/// Where a terminal's program runs: on this machine, or on another over its
/// ssh master.
pub enum Place {
    Here,
    #[cfg(unix)]
    Ssh(Control),
}

impl State {
    /// What a run's process ending so says to the runtime. Nothing for one
    /// the window stopped itself.
    pub fn standing(&self) -> Option<Standing> {
        match self {
            Self::Running => Some(Standing::Running),
            Self::Exited { success: true, .. } => Some(Standing::Exited),
            Self::Exited { success: false, .. } | Self::Failed(_) | Self::Lost => {
                Some(Standing::Failed)
            }
            Self::Stopped => None,
        }
    }
}

impl Place {
    /// Where a terminal on `machine` runs, and that machine's name when it
    /// is over ssh. Fails for a saved machine not connected.
    pub fn of(machine: Machine, cx: &App) -> anyhow::Result<(Self, Option<String>)> {
        let Machine::Saved(id) = machine else {
            return Ok((Self::Here, None));
        };
        #[cfg(unix)]
        {
            let machines = machines::of(cx).context("no machines")?;
            let machines = machines.read(cx);
            let name = machines.name(id).unwrap_or_else(|| id.to_string());
            if !Host::connected(cx, machine) {
                anyhow::bail!("{name} is not connected");
            }
            match machines.place(id) {
                Some(Self::Ssh(control)) => Ok((Self::Ssh(control), Some(name))),
                Some(Self::Here) => Ok((Self::Here, None)),
                None => anyhow::bail!("{name} is not connected"),
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (id, cx);
            anyhow::bail!("machines are not supported here")
        }
    }

    /// [`process::ENV`] as a remote command is given it.
    #[cfg(unix)]
    fn env() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        process::ENV
            .iter()
            .map(|(key, value)| ((*key).into(), (*value).into()))
            .collect()
    }
}

impl Buffer {
    /// The login shell of `machine` at `cwd`.
    pub fn shell(machine: Machine, cwd: &Path, cx: &mut Context<Self>) -> Self {
        match Place::of(machine, cx) {
            Ok((Place::Here, _)) => Self::open(cwd, None, Process::shell(cwd), cx),
            #[cfg(unix)]
            Ok((Place::Ssh(control), name)) => {
                let opened = Process::spawn_std(&control.login_shell(cwd, &Place::env()));
                Self::open(cwd, name, opened, cx)
            }
            Err(error) => Self::unreached(cwd, error, cx),
        }
    }

    /// `launch` on `machine` at `cwd`.
    pub fn agent(
        machine: Machine,
        cwd: &Path,
        launch: Option<&Interactive>,
        cx: &mut Context<Self>,
    ) -> Self {
        let place = match Place::of(machine, cx) {
            Ok(place) => place,
            Err(error) => return Self::unreached(cwd, error, cx),
        };
        let Some(launch) = launch else {
            let missing = anyhow::anyhow!("Set the agent's interactive executable.");
            return Self::open(cwd, None, Err(missing), cx);
        };
        match place {
            (Place::Here, _) => {
                let mut command = CommandBuilder::new(path::program(&launch.command));
                command.args(&launch.args);
                for (name, value) in &launch.env {
                    command.env(name, value);
                }
                command.cwd(cwd);
                Self::open(cwd, None, Process::spawn(command), cx)
            }
            #[cfg(unix)]
            (Place::Ssh(control), name) => {
                let mut command = exec::Command::new(&launch.command);
                command.args = launch.args.iter().map(Into::into).collect();
                command.cwd = Some(cwd.to_path_buf());
                command.env = Place::env();
                command.env.extend(
                    launch
                        .env
                        .iter()
                        .map(|(name, value)| (name.into(), value.into())),
                );
                let opened = Process::spawn_std(&control.build_command(&command));
                Self::open(cwd, name, opened, cx)
            }
        }
    }

    /// A terminal whose machine could not be reached, saying so.
    fn unreached(cwd: &Path, error: anyhow::Error, cx: &mut Context<Self>) -> Self {
        let line = format!("[{error:#}]\r\n");
        let mut this = Self::open(cwd, None, Err(error), cx);
        this.directory = cwd.to_path_buf();
        this.emulator.feed(line.as_bytes());
        this
    }

    /// `opened`, at `cwd`, run over the ssh connection of the machine
    /// `over` names where it is set.
    fn open(
        cwd: &Path,
        over: Option<String>,
        opened: anyhow::Result<(Process, mpsc::Receiver<Vec<u8>>)>,
        cx: &mut Context<Self>,
    ) -> Self {
        let directory = match over {
            Some(_) => cwd.to_path_buf(),
            None => cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf()),
        };
        let mut this = Self {
            directory,
            emulator: Emulator::new(80, 24),
            state: State::Running,
            title: None,
            over,
            shell: None,
            hold: None,
            _pump: None,
        };
        match opened {
            Ok((mut shell, mut output)) => {
                let exit = shell.exit.take().unwrap();
                this.shell = Some(shell);
                this._pump = Some(cx.spawn(async move |this, cx| {
                    while let Some(mut bytes) = output.next().await {
                        cx.background_executor().timer(INPUT_DELAY).await;
                        while bytes.len() < FEED_LIMIT
                            && let Ok(more) = output.try_recv()
                        {
                            bytes.extend_from_slice(&more);
                        }
                        if this.update(cx, |this, cx| this.feed(&bytes, cx)).is_err() {
                            return;
                        }
                    }
                    let state = match exit.await {
                        Ok(Ok(exit)) => State::Exited {
                            success: exit.success(),
                            code: exit.exit_code(),
                        },
                        Ok(Err(error)) => State::Failed(error.to_string()),
                        Err(error) => State::Failed(error.to_string()),
                    };
                    let _ = this.update(cx, |this, cx| {
                        this.shell = None;
                        this.emulator.release_hold();
                        this.state = state;
                        #[cfg(unix)]
                        if let (
                            Some(name),
                            State::Exited {
                                code: SSH_FAILED, ..
                            },
                        ) = (&this.over, &this.state)
                        {
                            let line = format!("\r\n[Connection to {name} closed]\r\n");
                            this.emulator.feed(line.as_bytes());
                            this.state = State::Lost;
                            cx.notify();
                            return;
                        }
                        cx.emit(Exited);
                        cx.notify();
                    });
                }));
            }
            Err(error) => this.state = State::Failed(error.to_string()),
        }
        this
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        if self.emulator.cols() == cols as usize && self.emulator.rows() == rows as usize {
            return;
        }
        self.emulator.resize(cols, rows);
        if let Some(shell) = &self.shell {
            let _ = shell.master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    }

    /// End the program. [`Exited`] is for one that ended by itself.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.shell.take().is_some() {
            self.state = State::Stopped;
            self._pump = None;
            self.hold = None;
            self.emulator.release_hold();
            cx.notify();
        }
    }

    pub(crate) fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        let reply = self.emulator.feed(bytes);
        self.write(reply);
        self.arm_hold_release(cx);
        // What the shell reports through `OSC 7` or `OSC 9;9` first:
        // PowerShell's `cd` does not move its process directory.
        if let Some(directory) = self
            .emulator
            .directory()
            .map(Path::to_path_buf)
            .or_else(|| {
                self.shell
                    .as_ref()
                    .filter(|_| self.over.is_none())
                    .and_then(|shell| shell.pid)
                    .and_then(process::directory)
            })
            && directory != self.directory
        {
            self.directory = directory;
            cx.emit(DirectoryChanged);
        }
        if self.emulator.title() != self.title.as_deref() {
            self.title = self.emulator.title().map(str::to_owned);
            cx.emit(Titled);
        }
        cx.notify();
    }

    pub fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty()
            && let Some(shell) = &self.shell
        {
            let _ = shell.input.send(bytes);
        }
    }

    /// Release a render hold the program never ended. The emulator has no
    /// clock, so a program that sets mode 2026 and dies would otherwise leave
    /// the grid on its half-drawn frame for good.
    ///
    /// Re-armed on every read: a program still writing inside its frame is
    /// alive, and this is here for one that is not.
    fn arm_hold_release(&mut self, cx: &mut Context<Self>) {
        if !self.emulator.render_hold() {
            self.hold = None;
            return;
        }
        self.hold = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOLD_TIMEOUT).await;
            let _ = this.update(cx, |this, cx| {
                this.emulator.release_hold();
                cx.notify();
            });
        }));
    }
}

pub(crate) struct DirectoryChanged;
impl EventEmitter<DirectoryChanged> for Buffer {}
pub(crate) struct Exited;
impl EventEmitter<Exited> for Buffer {}
/// The program set the terminal's title (`OSC 0` or `OSC 2`).
pub(crate) struct Titled;
impl EventEmitter<Titled> for Buffer {}
