//! The only dependency on Slint's generated-code API. Checked against 1.19.1.
//! Use accessibility properties, which survive without element debug metadata.

use slint::private_unstable_api::re_exports::{
    AccessibleStringProperty, DragArea, DropArea, FocusScope, ItemRc, ItemWeak, LogicalRect,
    Opacity, TouchArea, WindowInner,
};
use slint::{LogicalPosition, Window};

use super::{Bounds, InteractionError};

pub(super) struct Match {
    identity: ItemWeak,
    pub bounds: Bounds,
    pub hit: Option<LogicalPosition>,
    pub enabled: bool,
}

impl Match {
    pub fn same_item(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}

pub(super) fn lookup(window: &Window, id: &str) -> Result<Match, InteractionError> {
    let inner = WindowInner::from_pub(window);
    inner.ensure_tree_instantiated();
    let size = window.size().to_logical(window.scale_factor());
    let viewport = LogicalRect::from_size((size.width, size.height).into());
    let mut found = None;
    // Release the popup list borrow before evaluating property bindings.
    let roots = inner
        .try_component()
        .into_iter()
        .chain(
            inner
                .active_popups()
                .iter()
                .map(|popup| popup.component.clone()),
        )
        .collect::<Vec<_>>();
    for tree in roots {
        visit(&ItemRc::new_root(tree), id, viewport, &mut found)?;
    }
    found.ok_or_else(|| InteractionError::Missing(id.into()))
}

fn geometry(item: &ItemRc) -> LogicalRect {
    // geometry() is parent-relative. Slint already accounts for all ancestor
    // translations, including Flickable viewports and in-window popup offsets.
    let rect = item.geometry();
    LogicalRect::new(item.map_to_native_window(rect.origin), rect.size)
}

fn enabled(item: &ItemRc) -> bool {
    // Standard widgets and TextInput expose accessible-enabled. Bare input
    // areas can be disabled independently of their accessibility properties.
    item.accessible_string_property(AccessibleStringProperty::Enabled)
        .as_deref()
        != Some("false")
        && item
            .downcast::<TouchArea>()
            .is_none_or(|a| a.as_pin_ref().enabled())
        && item
            .downcast::<FocusScope>()
            .is_none_or(|a| a.as_pin_ref().enabled())
        && item
            .downcast::<DragArea>()
            .is_none_or(|a| a.as_pin_ref().enabled())
        && item
            .downcast::<DropArea>()
            .is_none_or(|a| a.as_pin_ref().enabled())
}

fn visit(
    item: &ItemRc,
    id: &str,
    mut clip: LogicalRect,
    found: &mut Option<Match>,
) -> Result<(), InteractionError> {
    if item
        .downcast::<Opacity>()
        .is_some_and(|o| o.as_pin_ref().opacity() <= 0.)
    {
        clip = LogicalRect::zero();
    }
    if item
        .accessible_string_property(AccessibleStringProperty::Id)
        .as_deref()
        == Some(id)
    {
        if found.is_some() {
            return Err(InteractionError::Ambiguous(id.into()));
        }
        let rect = geometry(item);
        let hit = rect.intersection(&clip).map(|visible| {
            let center = visible.center();
            LogicalPosition::new(center.x, center.y)
        });
        *found = Some(Match {
            identity: item.downgrade(),
            bounds: Bounds {
                x: rect.origin.x,
                y: rect.origin.y,
                width: rect.size.width,
                height: rect.size.height,
            },
            hit,
            enabled: enabled(item),
        });
    }
    // Walk hidden subtrees too. Their IDs remain queryable, and duplicate
    // IDs must not silently start resolving to a different item on scroll.
    if item.borrow().as_ref().clips_children() {
        clip = clip.intersection(&geometry(item)).unwrap_or_default();
    }
    let mut child = item.first_child();
    while let Some(next) = child {
        visit(&next, id, clip, found)?;
        child = next.next_sibling();
    }
    Ok(())
}
