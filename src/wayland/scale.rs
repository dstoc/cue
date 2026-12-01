use smithay_client_toolkit::dispatch2::Dispatch2;
use wayland_client::{
    Connection, Proxy, QueueHandle, globals::GlobalList, protocol::wl_surface::WlSurface,
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{Event, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

use super::{Overlay, Result};

struct NoEvents;

impl<I: Proxy> Dispatch2<I, Overlay> for NoEvents {
    fn event(&self, _: &mut Overlay, _: &I, _: I::Event, _: &Connection, _: &QueueHandle<Overlay>) {
    }
}

struct ScaleEvents;

impl Dispatch2<WpFractionalScaleV1, Overlay> for ScaleEvents {
    fn event(
        &self,
        state: &mut Overlay,
        _: &WpFractionalScaleV1,
        event: Event,
        _: &Connection,
        _: &QueueHandle<Overlay>,
    ) {
        if let Event::PreferredScale { scale } = event
            && scale > 0
        {
            state.scale.preferred = scale;
            state.dirty = true;
        }
    }
}

pub(super) struct Scale {
    fractional: Option<(WpFractionalScaleV1, WpViewport)>,
    // The fractional-scale protocol sends the scale in units of 1/120.
    preferred: u32,
    pub(super) integer: i32,
}

impl Scale {
    pub(super) fn bind(
        globals: &GlobalList,
        qh: &QueueHandle<Overlay>,
        surface: &WlSurface,
    ) -> Self {
        let fractional = (|| {
            let manager = globals
                .bind::<WpFractionalScaleManagerV1, _, _>(qh, 1..=1, NoEvents)
                .ok()?;
            let viewporter = globals
                .bind::<WpViewporter, _, _>(qh, 1..=1, NoEvents)
                .ok()?;
            let scale = manager.get_fractional_scale(surface, qh, ScaleEvents);
            let viewport = viewporter.get_viewport(surface, qh, NoEvents);
            manager.destroy();
            viewporter.destroy();
            Some((scale, viewport))
        })();
        Self {
            fractional,
            preferred: 120,
            integer: 1,
        }
    }

    pub(super) fn configure(
        &self,
        surface: &WlSurface,
        width: u32,
        height: u32,
    ) -> Result<(i32, i32)> {
        let numerator = if let Some((_, viewport)) = &self.fractional {
            viewport.set_destination(width.try_into()?, height.try_into()?);
            u64::from(self.preferred)
        } else if surface.version() >= 3 {
            surface.set_buffer_scale(self.integer);
            u64::try_from(self.integer)? * 120
        } else {
            120
        };
        let pixels = |logical| i32::try_from(((u64::from(logical) * numerator + 60) / 120).max(1));
        Ok((pixels(width)?, pixels(height)?))
    }
}

impl Drop for Scale {
    fn drop(&mut self) {
        if let Some((scale, viewport)) = &self.fractional {
            scale.destroy();
            viewport.destroy();
        }
    }
}
