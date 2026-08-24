//! Runtime heading geometry captured from native GPUI layout.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};
use umark_render_model::RenderNodeId;

#[derive(Clone, Copy, Debug)]
struct HeadingLayout {
    bounds: Bounds<Pixels>,
    frame: u128,
}

/// Shared frame-local heading bounds for reveal and visible-heading events.
#[derive(Clone, Debug, Default)]
pub(crate) struct HeadingLayoutRegistry {
    inner: Rc<RefCell<HeadingLayoutRegistryInner>>,
}

#[derive(Debug, Default)]
struct HeadingLayoutRegistryInner {
    frame: u128,
    layouts: HashMap<RenderNodeId, HeadingLayout>,
}

impl HeadingLayoutRegistry {
    pub(crate) fn begin_frame(&self) -> u128 {
        let mut inner = self.inner.borrow_mut();
        inner.frame += 1;
        inner.frame
    }

    pub(crate) fn clear(&self) {
        self.inner.borrow_mut().layouts.clear();
    }

    fn record(&self, node_id: RenderNodeId, bounds: Bounds<Pixels>, frame: u128) {
        self.inner
            .borrow_mut()
            .layouts
            .insert(node_id, HeadingLayout { bounds, frame });
    }

    pub(crate) fn bounds(&self, node_id: RenderNodeId) -> Option<Bounds<Pixels>> {
        let inner = self.inner.borrow();
        let layout = inner.layouts.get(&node_id)?;
        (layout.frame == inner.frame).then_some(layout.bounds)
    }

    pub(crate) fn current(&self) -> Vec<(RenderNodeId, Bounds<Pixels>)> {
        let inner = self.inner.borrow();
        inner
            .layouts
            .iter()
            .filter_map(|(node_id, layout)| {
                (layout.frame == inner.frame).then_some((*node_id, layout.bounds))
            })
            .collect()
    }
}

/// Wraps a native heading and records its exact laid-out window bounds.
pub(crate) struct MeasuredHeading {
    child: AnyElement,
    node_id: RenderNodeId,
    registry: HeadingLayoutRegistry,
    frame: u128,
    request_next_frame: bool,
}

impl MeasuredHeading {
    pub(crate) fn new(
        child: impl IntoElement,
        node_id: RenderNodeId,
        registry: HeadingLayoutRegistry,
        frame: u128,
        request_next_frame: bool,
    ) -> Self {
        Self {
            child: child.into_any_element(),
            node_id,
            registry,
            frame,
            request_next_frame,
        }
    }
}

impl Element for MeasuredHeading {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.registry.record(self.node_id, bounds, self.frame);
        self.child.prepaint(window, cx);
        if self.request_next_frame {
            window.request_animation_frame();
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

impl IntoElement for MeasuredHeading {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}
