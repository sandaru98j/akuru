//! Pure Rust Wayland Input Method daemon (`zwp_input_method_v2` + `zwp_virtual_keyboard_v1`).
//!
//! Designed for Hyprland and other wlroots-based compositors:
//! - Listens on `$XDG_RUNTIME_DIR/akuru.sock` for `akuru toggle`, `akuru set`, and `akuru waybar`.
//! - Releases the keyboard grab in `English` (`EN`) mode for zero input overhead.
//! - Grabs the keyboard when `Sinhala`, `German`, or `Spanish` is active on a text input,
//!   feeds events through [`Engine`], sends `commit_string` / `set_preedit_string`, and
//!   forwards unconsumed keys via `zwp_virtual_keyboard_v1`.

use std::collections::HashSet;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::atomic::{AtomicBool, Ordering};

use wayland_client::protocol::wl_keyboard::{KeyState, KeymapFormat};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_keyboard_grab_v2::{
    self, ZwpInputMethodKeyboardGrabV2,
};
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_v2::{
    self, ZwpInputMethodV2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use xkbcommon::xkb;

use crate::ipc::{IpcRequest, IpcServer, socket_path};
use crate::{Action, Engine, Key, KeyEvent, Layout, Modifiers};

// Standard Linux evdev keycodes for Left Alt and Right Alt (AltGr).
const EVDEV_KEY_LEFTALT: u32 = 56;
const EVDEV_KEY_RIGHTALT: u32 = 100;

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_shutdown_signal(_sig: libc::c_int) {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    STOP_REQUESTED.store(false, Ordering::SeqCst);
    unsafe {
        let handler = handle_shutdown_signal as *const () as libc::sighandler_t;
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
    }
}

struct DaemonState {
    seat: Option<WlSeat>,
    im_manager: Option<ZwpInputMethodManagerV2>,
    vk_manager: Option<ZwpVirtualKeyboardManagerV1>,

    input_method: Option<ZwpInputMethodV2>,
    virtual_keyboard: Option<ZwpVirtualKeyboardV1>,
    keyboard_grab: Option<ZwpInputMethodKeyboardGrabV2>,

    xkb_context: xkb::Context,
    xkb_keymap: Option<xkb::Keymap>,
    xkb_state: Option<xkb::State>,

    /// Double-buffered activation state from `zwp_input_method_v2`.
    pending_active: bool,
    im_active: bool,
    /// Must equal the exact number of `zwp_input_method_v2::Event::Done` events received.
    serial: u32,

    /// Keys whose press was forwarded to `virtual_keyboard` so we forward matching releases.
    forwarded_keys: HashSet<u32>,
    left_alt_down: bool,
    right_alt_down: bool,

    engine: Engine,
    ipc: IpcServer,
}

impl DaemonState {
    fn new(ipc: IpcServer) -> Self {
        Self {
            seat: None,
            im_manager: None,
            vk_manager: None,
            input_method: None,
            virtual_keyboard: None,
            keyboard_grab: None,
            xkb_context: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
            xkb_keymap: None,
            xkb_state: None,
            pending_active: false,
            im_active: false,
            serial: 0,
            forwarded_keys: HashSet::new(),
            left_alt_down: false,
            right_alt_down: false,
            engine: Engine::default(),
            ipc,
        }
    }

    fn sync_keyboard_grab(&mut self, qh: &QueueHandle<Self>) {
        let should_grab = self.im_active && self.engine.active != Layout::English;
        if should_grab && self.keyboard_grab.is_none() {
            if let Some(im) = &self.input_method {
                self.keyboard_grab = Some(im.grab_keyboard(qh, ()));
            }
        } else if !should_grab {
            self.release_grab();
        }
    }

    fn release_grab(&mut self) {
        if let Some(grab) = self.keyboard_grab.take() {
            grab.release();
        }
        // Release any keys still held down on the virtual keyboard so nothing gets stuck.
        if let Some(vk) = &self.virtual_keyboard {
            for key in self.forwarded_keys.drain() {
                vk.key(0, key, 0);
            }
        } else {
            self.forwarded_keys.clear();
        }
        self.left_alt_down = false;
        self.right_alt_down = false;
    }

    fn commit_im(&self, commit: Option<String>, preedit: Option<String>) {
        if !self.im_active {
            return;
        }
        let Some(im) = &self.input_method else {
            return;
        };
        if let Some(text) = commit
            && !text.is_empty()
        {
            im.commit_string(text);
        }
        let p = preedit.unwrap_or_default();
        let cursor = p.len() as i32;
        im.set_preedit_string(p, cursor, cursor);
        im.commit(self.serial);
    }

    fn handle_ipc_requests(&mut self, qh: &QueueHandle<Self>) {
        let mut requests = Vec::new();
        let current = self.engine.active;

        // First accept connections and respond immediately with the resulting layout.
        let mut next_layout = current;
        let mut layout_changed = false;
        let mut flushed: Option<String> = None;

        self.ipc.accept_pending(|req| {
            requests.push(req.clone());
            match req {
                IpcRequest::Toggle => {
                    let (layout, f) = self.engine.cycle_layout();
                    if let Some(text) = f {
                        flushed.get_or_insert_with(String::new).push_str(&text);
                    }
                    next_layout = layout;
                    layout_changed = true;
                    Ok(layout)
                }
                IpcRequest::Set(target) => {
                    if let Some(text) = self.engine.set_layout(target) {
                        flushed.get_or_insert_with(String::new).push_str(&text);
                    }
                    if target != next_layout {
                        next_layout = target;
                        layout_changed = true;
                    }
                    Ok(target)
                }
                IpcRequest::Status | IpcRequest::Watch => Ok(self.engine.active),
            }
        });

        if flushed.is_some() {
            self.commit_im(flushed, None);
        }
        if layout_changed {
            self.sync_keyboard_grab(qh);
            self.ipc.broadcast(self.engine.active);
        }
    }

    fn forward_key(&mut self, time: u32, key: u32, pressed: bool) {
        if let Some(vk) = &self.virtual_keyboard {
            vk.key(time, key, u32::from(pressed));
        }
        if pressed {
            self.forwarded_keys.insert(key);
        } else {
            self.forwarded_keys.remove(&key);
        }
    }

    fn decode_key_event(&self, evdev_key: u32) -> Option<(KeyEvent, bool)> {
        let state = self.xkb_state.as_ref()?;
        let keymap = self.xkb_keymap.as_ref()?;
        let xkb_code = xkb::Keycode::new(evdev_key + 8);

        let effective_sym = state.key_get_one_sym(xkb_code);
        if is_modifier_keysym(effective_sym) {
            return Some((
                KeyEvent {
                    key: Key::Other,
                    mods: Modifiers::default(),
                },
                true,
            ));
        }

        let shift = state.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE);
        let caps = state.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_EFFECTIVE);
        let ctrl = state.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE);
        let super_key = state.mod_name_is_active(xkb::MOD_NAME_LOGO, xkb::STATE_MODS_EFFECTIVE);
        let level3 = state.mod_name_is_active("Mod5", xkb::STATE_MODS_EFFECTIVE)
            || state.mod_name_is_active("LevelThree", xkb::STATE_MODS_EFFECTIVE);

        let altgr = self.right_alt_down || level3;
        let alt = self.left_alt_down
            || (!self.right_alt_down
                && state.mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE));

        let mods = Modifiers {
            shift,
            alt,
            altgr,
            ctrl,
            super_key,
        };

        let key = match effective_sym {
            xkb::Keysym::BackSpace => Key::Backspace,
            xkb::Keysym::space => Key::Space,
            xkb::Keysym::Return | xkb::Keysym::KP_Enter => Key::Enter,
            xkb::Keysym::Tab | xkb::Keysym::ISO_Left_Tab => Key::Tab,
            xkb::Keysym::Escape => Key::Escape,
            _ => {
                // Look up base US-QWERTY character at level 0/1 (ignoring AltGr/Level3 remaps)
                // so AltGr+o always sends KeyEvent::altgr('o') to akuru's layout tables.
                let base_sym = keymap
                    .key_get_syms_by_level(xkb_code, 0, u32::from(shift))
                    .first()
                    .copied()
                    .unwrap_or(effective_sym);

                if let Some(mut ch) = keysym_to_char(base_sym) {
                    if caps && ch.is_ascii_alphabetic() {
                        ch = if shift {
                            ch.to_ascii_lowercase()
                        } else {
                            ch.to_ascii_uppercase()
                        };
                    }
                    Key::Char(ch)
                } else {
                    Key::Other
                }
            }
        };

        Some((KeyEvent { key, mods }, false))
    }

    fn handle_grabbed_key(&mut self, time: u32, key: u32, pressed: bool, qh: &QueueHandle<Self>) {
        // Track Left Alt and Right Alt (AltGr) directly by evdev keycode so AltGr
        // works out of the box even without `lv3:ralt_switch` in Hyprland config.
        if key == EVDEV_KEY_RIGHTALT {
            self.right_alt_down = pressed;
            // Swallow Right Alt while grabbed so Firefox/GTK don't open menu bars on AltGr release.
            return;
        }
        if key == EVDEV_KEY_LEFTALT {
            self.left_alt_down = pressed;
            self.forward_key(time, key, pressed);
            return;
        }

        if !pressed {
            if self.forwarded_keys.contains(&key) {
                self.forward_key(time, key, false);
            }
            return;
        }

        let Some((event, is_modifier)) = self.decode_key_event(key) else {
            self.forward_key(time, key, true);
            return;
        };

        if is_modifier {
            self.forward_key(time, key, true);
            return;
        }

        match self.engine.process_key(event) {
            Action::PassThrough => {
                self.forward_key(time, key, true);
            }
            Action::FlushAndPassThrough(text) => {
                self.commit_im(Some(text), None);
                self.forward_key(time, key, true);
            }
            Action::Handled { commit, preedit } => {
                self.commit_im(commit, preedit);
            }
            Action::LayoutChanged { layout, commit } => {
                self.commit_im(commit, None);
                self.sync_keyboard_grab(qh);
                self.ipc.broadcast(layout);
            }
        }
    }
}

fn is_modifier_keysym(sym: xkb::Keysym) -> bool {
    matches!(
        sym,
        xkb::Keysym::Shift_L
            | xkb::Keysym::Shift_R
            | xkb::Keysym::Control_L
            | xkb::Keysym::Control_R
            | xkb::Keysym::Alt_L
            | xkb::Keysym::Alt_R
            | xkb::Keysym::Super_L
            | xkb::Keysym::Super_R
            | xkb::Keysym::Meta_L
            | xkb::Keysym::Meta_R
            | xkb::Keysym::ISO_Level3_Shift
            | xkb::Keysym::Mode_switch
            | xkb::Keysym::Caps_Lock
            | xkb::Keysym::Num_Lock
            | xkb::Keysym::Scroll_Lock
    )
}

fn keysym_to_char(sym: xkb::Keysym) -> Option<char> {
    let cp = xkb::keysym_to_utf32(sym);
    if cp == 0 {
        return None;
    }
    char::from_u32(cp).filter(|c| !c.is_control())
}

impl Dispatch<WlRegistry, ()> for DaemonState {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind::<WlSeat, _, _>(name, version.min(9), qh, ()));
                }
                "zwp_input_method_manager_v2" if state.im_manager.is_none() => {
                    state.im_manager =
                        Some(registry.bind::<ZwpInputMethodManagerV2, _, _>(name, 1, qh, ()));
                }
                "zwp_virtual_keyboard_manager_v1" if state.vk_manager.is_none() => {
                    state.vk_manager =
                        Some(registry.bind::<ZwpVirtualKeyboardManagerV1, _, _>(name, 1, qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for DaemonState {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wayland_client::protocol::wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpInputMethodManagerV2, ()> for DaemonState {
    fn event(
        _: &mut Self,
        _: &ZwpInputMethodManagerV2,
        _: wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpVirtualKeyboardManagerV1, ()> for DaemonState {
    fn event(
        _: &mut Self,
        _: &ZwpVirtualKeyboardManagerV1,
        _: wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpVirtualKeyboardV1, ()> for DaemonState {
    fn event(
        _: &mut Self,
        _: &ZwpVirtualKeyboardV1,
        _: wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for DaemonState {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_v2::Event::Activate => {
                state.pending_active = true;
            }
            zwp_input_method_v2::Event::Deactivate => {
                state.pending_active = false;
            }
            zwp_input_method_v2::Event::Done => {
                state.serial = state.serial.wrapping_add(1);
                let was_active = state.im_active;
                state.im_active = state.pending_active;

                if !state.im_active && was_active {
                    state.engine.reset();
                    state.release_grab();
                } else if state.im_active {
                    state.sync_keyboard_grab(qh);
                }
            }
            zwp_input_method_v2::Event::Unavailable => {
                eprintln!(
                    "akuru: input_method_v2 is unavailable (is another IME like fcitx5/ibus running?)"
                );
                STOP_REQUESTED.store(true, Ordering::SeqCst);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for DaemonState {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_keyboard_grab_v2::Event::Keymap { format, fd, size } => {
                let raw_format = match format {
                    WEnum::Value(f) => f as u32,
                    WEnum::Unknown(v) => v,
                };
                if let Some(vk) = &state.virtual_keyboard {
                    vk.keymap(raw_format, fd.as_fd(), size);
                }
                if matches!(format, WEnum::Value(KeymapFormat::XkbV1)) {
                    let parsed = unsafe {
                        xkb::Keymap::new_from_fd(
                            &state.xkb_context,
                            fd,
                            size as usize,
                            xkb::KEYMAP_FORMAT_TEXT_V1,
                            xkb::KEYMAP_COMPILE_NO_FLAGS,
                        )
                    };
                    if let Ok(Some(keymap)) = parsed {
                        state.xkb_state = Some(xkb::State::new(&keymap));
                        state.xkb_keymap = Some(keymap);
                    }
                }
            }
            zwp_input_method_keyboard_grab_v2::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(xkb_state) = &mut state.xkb_state {
                    xkb_state.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
                if let Some(vk) = &state.virtual_keyboard {
                    vk.modifiers(mods_depressed, mods_latched, mods_locked, group);
                }
            }
            zwp_input_method_keyboard_grab_v2::Event::Key {
                time, key, state: ks, ..
            } => {
                let pressed = match ks {
                    WEnum::Value(KeyState::Pressed) => true,
                    WEnum::Value(KeyState::Released) => false,
                    _ => return,
                };
                state.handle_grabbed_key(time, key, pressed, qh);
            }
            zwp_input_method_keyboard_grab_v2::Event::RepeatInfo { .. } => {}
            _ => {}
        }
    }
}

/// Start the live Wayland input-method daemon and IPC server.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    install_signal_handlers();

    let sock_path = socket_path();
    let ipc = IpcServer::bind(sock_path.clone())?;

    let conn = Connection::connect_to_env().map_err(|e| {
        io::Error::other(format!(
            "failed to connect to Wayland display (is WAYLAND_DISPLAY set?): {e}"
        ))
    })?;

    let display = conn.display();
    let mut event_queue = conn.new_event_queue::<DaemonState>();
    let qh = event_queue.handle();

    let mut state = DaemonState::new(ipc);
    display.get_registry(&qh, ());
    event_queue.roundtrip(&mut state)?;

    let seat = state
        .seat
        .clone()
        .ok_or("Wayland compositor did not advertise wl_seat")?;
    let im_manager = state.im_manager.clone().ok_or(
        "Wayland compositor does not support zwp_input_method_manager_v2 (required by akuru)",
    )?;
    let vk_manager = state.vk_manager.clone().ok_or(
        "Wayland compositor does not support zwp_virtual_keyboard_manager_v1 (required by akuru)",
    )?;

    state.input_method = Some(im_manager.get_input_method(&seat, &qh, ()));
    state.virtual_keyboard = Some(vk_manager.create_virtual_keyboard(&seat, &qh, ()));
    event_queue.roundtrip(&mut state)?;

    eprintln!(
        "akuru daemon ready (socket: {}, layout: {})",
        sock_path.display(),
        state.engine.active.label()
    );

    let ipc_fd = state.ipc.raw_fd();

    while !STOP_REQUESTED.load(Ordering::SeqCst) {
        event_queue.dispatch_pending(&mut state)?;
        conn.flush()?;

        // Prepare non-blocking Wayland read and poll both Wayland + IPC fds together.
        let read_guard = match conn.prepare_read() {
            Some(guard) => guard,
            None => {
                event_queue.dispatch_pending(&mut state)?;
                continue;
            }
        };

        let wl_fd = read_guard.connection_fd().as_raw_fd();
        let mut fds = [
            libc::pollfd {
                fd: wl_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: ipc_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];

        let ret = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 500) };
        if ret < 0 {
            drop(read_guard);
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err.into());
        }

        if (fds[0].revents & libc::POLLIN) != 0 {
            read_guard.read()?;
            event_queue.dispatch_pending(&mut state)?;
        } else {
            drop(read_guard);
        }

        if (fds[0].revents & (libc::POLLERR | libc::POLLHUP)) != 0 {
            eprintln!("akuru: Wayland compositor connection closed");
            break;
        }

        if (fds[1].revents & libc::POLLIN) != 0 {
            state.handle_ipc_requests(&qh);
        }
    }

    state.release_grab();
    let _ = conn.flush();
    Ok(())
}
