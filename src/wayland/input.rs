use super::Overlay;
use cue::render;
use smithay_client_toolkit::{
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardData, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::WaylandSurface,
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{
        wl_keyboard::WlKeyboard, wl_pointer::WlPointer, wl_seat::WlSeat, wl_surface::WlSurface,
    },
};

#[derive(Default)]
pub(super) struct SeatInput {
    keyboard: Option<WlKeyboard>,
    owns_keyboard: bool,
    modifiers: Modifiers,
    backspace_popped: bool,
    pointer: Option<WlPointer>,
    wheel_fraction: f64,
}

impl SeatHandler for Overlay {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        let input = self.input.entry(seat.clone()).or_default();
        match capability {
            Capability::Keyboard => match self.seats.get_keyboard_with_repeat(
                qh,
                &seat,
                None,
                self.handle.clone(),
                Box::new(|app, kb, event| app.key(kb, event, true)),
            ) {
                Ok(kb) => input.keyboard = Some(kb),
                Err(e) => self.input_error = Some(e.into()),
            },
            Capability::Pointer => match self.seats.get_pointer(qh, &seat) {
                Ok(pointer) => input.pointer = Some(pointer),
                Err(e) => self.input_error = Some(e.into()),
            },
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if let Some(input) = self.input.get_mut(&seat) {
            match capability {
                Capability::Keyboard => {
                    input.modifiers = Modifiers::default();
                    input.owns_keyboard = false;
                    if let Some(kb) = input.keyboard.take()
                        && kb.version() >= 3
                    {
                        kb.release();
                    }
                }
                Capability::Pointer => {
                    input.wheel_fraction = 0.0;
                    if let Some(pointer) = input.pointer.take()
                        && pointer.version() >= 3
                    {
                        pointer.release();
                    }
                }
                _ => {}
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: WlSeat) {
        self.input.remove(&seat);
    }
}

impl Overlay {
    fn keyboard_input(&mut self, kb: &WlKeyboard) -> Option<&mut SeatInput> {
        self.input
            .get_mut(kb.data::<KeyboardData<Self, ()>>()?.seat())
    }

    pub(super) fn owns_keyboard(&self) -> bool {
        self.input
            .values()
            .filter(|seat| seat.owns_keyboard)
            .count()
            == 1
    }

    fn key(&mut self, kb: &WlKeyboard, event: KeyEvent, repeated: bool) {
        if self.exit.is_some()
            || repeated
                && matches!(
                    event.keysym,
                    Keysym::Return | Keysym::KP_Enter | Keysym::Escape
                )
        {
            return;
        }
        let Some(data) = kb.data::<KeyboardData<Self, ()>>() else {
            return;
        };
        let Some(input) = self.input.get_mut(data.seat()) else {
            return;
        };
        let modifiers = input.modifiers;
        match event.keysym {
            Keysym::Escape => {
                self.cancel_restore();
                let effect = self.palette.back();
                self.apply(effect);
            }
            Keysym::Return | Keysym::KP_Enter => {
                let effect = self.palette.activate(modifiers.ctrl);
                self.apply(effect);
            }
            Keysym::Up => self.palette.move_selection(-1),
            Keysym::Down => self.palette.move_selection(1),
            Keysym::Left => self.palette.move_left(),
            Keysym::Right => self.palette.move_right(),
            Keysym::Home => self.palette.move_home(),
            Keysym::End => self.palette.move_end(),
            Keysym::BackSpace => {
                // A held key edits only the field where the press started.
                if repeated && (input.backspace_popped || self.palette.query().is_empty()) {
                    return;
                }
                input.backspace_popped = self.palette.backspace();
                if input.backspace_popped {
                    self.cancel_restore();
                }
            }
            Keysym::Delete => self.palette.delete(),
            _ if !modifiers.ctrl && !modifiers.logo && !modifiers.alt => {
                if let Some(text) = event.utf8
                    && !text.is_empty()
                    && !text.chars().any(char::is_control)
                {
                    self.palette.insert(&text);
                } else {
                    return;
                }
            }
            _ => return,
        }
        self.dirty = true;
    }
}

impl KeyboardHandler for Overlay {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        kb: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        let on_layer = surface == self.layer.wl_surface();
        if let Some(input) = self.keyboard_input(kb) {
            input.owns_keyboard = on_layer;
        }
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        kb: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
    ) {
        if surface == self.layer.wl_surface()
            && let Some(input) = self.keyboard_input(kb)
        {
            input.owns_keyboard = false;
        }
    }
    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        kb: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(kb, event, false);
    }
    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        kb: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(kb, event, true);
    }
    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        kb: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        if let Some(data) = kb.data::<KeyboardData<Self, ()>>()
            && let Some(input) = self.input.get_mut(data.seat())
        {
            input.modifiers = modifiers;
        }
    }
}

impl PointerHandler for Overlay {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        let Some((width, height)) = self.size else {
            return;
        };
        for event in events {
            if &event.surface != self.layer.wl_surface() {
                continue;
            }
            match event.kind {
                PointerEventKind::Motion { .. } | PointerEventKind::Press { button: 0x110, .. } => {
                    if let Some(row) = render::row_at(
                        &self.palette,
                        width,
                        height,
                        event.position.0,
                        event.position.1,
                    ) && self.palette.select_visible(row)
                    {
                        self.dirty = true;
                        if matches!(event.kind, PointerEventKind::Press { .. }) {
                            let effect = self.palette.activate(false);
                            self.apply(effect);
                        }
                    }
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let Some(input) = self
                        .input
                        .values_mut()
                        .find(|input| input.pointer.as_ref() == Some(pointer))
                    else {
                        continue;
                    };
                    // Wheel detents can arrive in fractions. Finger scrolling supplies logical pixels.
                    input.wheel_fraction += if vertical.value120 != 0 {
                        f64::from(vertical.value120) / 120.0
                    } else if vertical.discrete != 0 {
                        f64::from(vertical.discrete)
                    } else {
                        vertical.absolute / 48.0
                    };
                    let rows = input.wheel_fraction.trunc();
                    input.wheel_fraction -= rows;
                    if rows != 0.0 {
                        self.palette.scroll(rows as isize);
                        self.dirty = true;
                    }
                    if vertical.stop {
                        input.wheel_fraction = 0.0;
                    }
                }
                _ => {}
            }
        }
    }
}
