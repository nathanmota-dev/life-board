use std::os::unix::net::UnixStream;

use rustix::event::{PollFd, PollFlags, poll};
use tokio::sync::{mpsc::UnboundedSender, oneshot, watch};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
use x11rb::rust_connection::RustConnection;

use super::{Action, Backend, Binding, Language, Result, register};

const SPACE: u32 = 0x20;
const NUM_LOCK: u32 = 0xff7f;
const SCROLL_LOCK: u32 = 0xff14;

struct X11 {
    connection: RustConnection,
    root: u32,
    space: u8,
    modifiers: Vec<ModMask>,
}

impl X11 {
    fn connect() -> Result<Self> {
        let (connection, screen) = x11rb::connect(None)?;
        let setup = connection.setup();
        let root = setup.roots[screen].root;
        let first = setup.min_keycode;
        let mapping = connection.get_keyboard_mapping(first, setup.max_keycode - first + 1)?.reply()?;
        let width = usize::from(mapping.keysyms_per_keycode);
        if width == 0 {
            return Err("the X server has no keyboard mapping".into());
        }
        let keys = |symbol| {
            mapping
                .keysyms
                .chunks_exact(width)
                .enumerate()
                .filter_map(move |(offset, syms)| syms.contains(&symbol).then_some(first + offset as u8))
        };
        let space = keys(SPACE).next().ok_or("the X server has no Space key")?;
        let lock_keys: Vec<_> = keys(NUM_LOCK).chain(keys(SCROLL_LOCK)).collect();
        let modmap = connection.get_modifier_mapping()?.reply()?;
        let mut modifiers = vec![ModMask::CONTROL | ModMask::SHIFT];
        add_lock(&mut modifiers, ModMask::LOCK);
        let width = usize::from(modmap.keycodes_per_modifier());
        if width != 0 {
            // Core X11 assigns Lock to Caps Lock. Num/Scroll Lock can use different Mod slots.
            for (slot, codes) in modmap.keycodes.chunks_exact(width).enumerate().skip(3) {
                if codes.iter().any(|code| lock_keys.contains(code)) {
                    add_lock(&mut modifiers, ModMask::from(1u16 << slot));
                }
            }
        }
        Ok(Self { connection, root, space, modifiers })
    }

    fn listen(&self, actions: &UnboundedSender<Action>, shutdown: &UnixStream) -> Result<()> {
        let mut sockets = [PollFd::new(self.connection.stream(), PollFlags::IN), PollFd::new(shutdown, PollFlags::IN)];
        loop {
            while let Some(event) = self.connection.poll_for_event()? {
                if let Event::KeyPress(key) = event
                    && key.detail == self.space
                {
                    let _ = actions.send(Action::Capture { activation_token: None });
                }
            }
            match poll(&mut sockets, None) {
                Ok(_) if !sockets[1].revents().is_empty() => return Ok(()),
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

fn add_lock(modifiers: &mut Vec<ModMask>, lock: ModMask) {
    let with_lock: Vec<_> = modifiers.iter().map(|&mask| mask | lock).collect();
    modifiers.extend(with_lock);
}

impl Backend for X11 {
    async fn existing(&self) -> Result<Option<Binding>> {
        // The server removes passive grabs when their client disconnects.
        Ok(None)
    }

    async fn bind(&self, _language: Language) -> Result<Option<Binding>> {
        for &modifiers in &self.modifiers {
            self.connection
                .grab_key(false, self.root, modifiers, self.space, GrabMode::ASYNC, GrabMode::ASYNC)?
                .check()?;
        }
        Ok(Some(Binding { label: Some("Ctrl+Shift+Space".into()) }))
    }
}

pub async fn run(
    language: Language,
    actions: &UnboundedSender<Action>,
    label: &watch::Sender<Option<String>>,
    mut stopped: oneshot::Receiver<()>,
) -> Result<()> {
    let (wake, shutdown) = UnixStream::pair()?;
    let actions = actions.clone();
    let label = label.clone();
    let mut listener = tokio::task::spawn_blocking(move || {
        let x11 = X11::connect()?;
        label.send_replace(futures_lite::future::block_on(register(&x11, language))?);
        x11.listen(&actions, &shutdown)
    });
    tokio::select! {
        result = &mut listener => result?,
        _ = &mut stopped => {
            drop(wake);
            listener.await?
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grabs_the_chord_with_each_combination_of_lock_modifiers() {
        let chord = ModMask::CONTROL | ModMask::SHIFT;
        let mut masks = vec![chord];
        add_lock(&mut masks, ModMask::LOCK);
        add_lock(&mut masks, ModMask::M2);
        assert_eq!(masks, [chord, chord | ModMask::LOCK, chord | ModMask::M2, chord | ModMask::LOCK | ModMask::M2]);
    }
}
