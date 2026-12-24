//! A glass box that grows out of a point, with its text growing along.

use gitnewton_glass::{PanelStyle, paint_panel};
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Point, Window,
};

/// Wraps `child` in glass and scales both around `origin`.
pub fn grow(child: impl IntoElement, style: PanelStyle, origin: Point<Pixels>, scale: f32) -> Grow {
    Grow {
        child: child.into_any_element(),
        style,
        origin,
        scale,
    }
}

pub struct Grow {
    child: AnyElement,
    style: PanelStyle,
    origin: Point<Pixels>,
    scale: f32,
}

impl Element for Grow {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let (origin, scale) = (self.origin, self.scale);
        let scaled = Bounds {
            origin: origin + (bounds.origin - origin) * scale,
            size: bounds.size.map(|length| length * scale),
        };
        paint_panel(
            window,
            scaled,
            PanelStyle {
                scale,
                ..self.style
            },
        );
        window.with_text_transformation(scale, origin, |window| self.child.paint(window, cx));
    }
}
