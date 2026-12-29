//! The only dependency on Slint's generated-code API. Checked against 1.19.1.
//! Accessibility properties survive without element debug metadata.

use std::rc::{Rc, Weak};

use slint::platform::WindowAdapter;
use slint::private_unstable_api::re_exports::{
    AccessibleStringProperty as Property, ComplexText, DragArea, DropArea, FocusScope, ItemRc,
    ItemWeak, LogicalRect, Opacity, Orientation, SimpleText, StyledTextItem, TextInput,
    TextOverflow, TouchArea, WindowInner,
};
use slint::{SharedString, Window};

use super::{Bounds, Element, HeadlessWindow, Role, Selector};

#[derive(Clone)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent Slint properties, not mutually exclusive states"
)]
pub(super) struct Match {
    identity: ItemWeak,
    parent: Option<Rc<Ancestor>>,
    pub id: SharedString,
    pub label: SharedString,
    pub role: Role,
    pub bounds: Bounds,
    pub visible: Option<Bounds>,
    pub enabled: bool,
    pub focused: bool,
    pub selected: bool,
    pub checked: bool,
    pub text_overflow: bool,
    pub clipped_text: bool,
}

// Siblings share a weak path to the window or popup. The values of clip,
// opacity and geometry are deliberately never cached between interactions.
struct Ancestor {
    identity: ItemWeak,
    parent: Option<Rc<Self>>,
}

pub(super) struct Target {
    pub visible: Option<Bounds>,
    pub enabled: bool,
}

impl Match {
    pub fn target(&self, window: &Window) -> Option<Target> {
        let inner = WindowInner::from_pub(window);
        inner.ensure_tree_instantiated();
        let item = self.identity.upgrade()?;
        if item
            .accessible_string_property(Property::Id)
            .unwrap_or_default()
            != self.id
        {
            return None;
        }
        let mut clip = viewport(window);
        let mut root = item.clone();
        let mut parent = self.parent.as_deref();
        while let Some(ancestor) = parent {
            root = ancestor.identity.upgrade()?;
            clip = child_clip(&root, opacity_clip(&root, clip));
            parent = ancestor.parent.as_deref();
        }
        if !inner
            .try_component()
            .is_some_and(|tree| root.is_root_item_of(&tree))
            && !inner
                .active_popups()
                .iter()
                .any(|popup| root.is_root_item_of(&popup.component))
        {
            return None;
        }
        Some(Target {
            visible: visible_bounds(geometry(&item), opacity_clip(&item, clip)),
            enabled: enabled(&item),
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Query<'a> {
    One(&'a Selector),
    AllByRole(Role),
    Focused,
    Layout,
}

struct Search<'a> {
    query: Query<'a>,
    window: Weak<HeadlessWindow>,
    focus: Option<ItemRc>,
    found: Vec<Element>,
}

pub(super) fn query(adapter: &Rc<HeadlessWindow>, query: Query<'_>) -> Vec<Element> {
    let window = adapter.window();
    let inner = WindowInner::from_pub(window);
    inner.ensure_tree_instantiated();
    let viewport = viewport(window);
    // Slint keeps the last focus item to restore it on window activation.
    let focus = inner.focus_item.borrow().upgrade().filter(|item| {
        item.downcast::<FocusScope>()
            .is_none_or(|s| s.as_pin_ref().has_focus())
            && item
                .downcast::<TextInput>()
                .is_none_or(|t| t.as_pin_ref().has_focus())
    });
    let mut search = Search {
        query,
        window: Rc::downgrade(adapter),
        focus,
        found: Vec::new(),
    };
    if matches!(query, Query::Focused) && search.focus.is_none() {
        return search.found;
    }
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
        search.visit(&ItemRc::new_root(tree), None, viewport);
        if search.done() {
            break;
        }
    }
    search.found
}

fn viewport(window: &Window) -> LogicalRect {
    let size = window.size().to_logical(window.scale_factor());
    LogicalRect::from_size((size.width, size.height).into())
}

fn visible_bounds(rect: LogicalRect, clip: LogicalRect) -> Option<Bounds> {
    // A round trip through max_x - min_x can lose fractional precision.
    if !rect.is_empty() && clip.contains_rect(&rect) {
        Some(bounds(rect))
    } else {
        rect.intersection(&clip).map(bounds)
    }
}

fn bounds(rect: LogicalRect) -> Bounds {
    Bounds {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    }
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
    item.accessible_string_property(Property::Enabled)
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

// Report the minimum space the renderer needs, including height at the current
// wrap width. Elision is an explicit request to abbreviate, not overflow.
fn inspect_text(item: &ItemRc, clip: LogicalRect, pending: &mut Pending) {
    if clip.is_empty() {
        return;
    }
    let measurable = if let Some(text) = item.downcast::<ComplexText>() {
        text.as_pin_ref().overflow() != TextOverflow::Elide && !text.as_pin_ref().text().is_empty()
    } else if let Some(text) = item.downcast::<SimpleText>() {
        !text.as_pin_ref().text().is_empty()
    } else {
        item.downcast::<StyledTextItem>().is_some()
    };
    if !measurable {
        return;
    }
    let rect = geometry(item);
    let Some(visible) = rect.intersection(&clip) else {
        return;
    };
    let Some(adapter) = item.window_adapter() else {
        return;
    };
    let minimum = |axis, constraint| {
        item.borrow()
            .as_ref()
            .layout_info(axis, constraint, &adapter, item)
            .min
    };
    let width = minimum(Orientation::Horizontal, -1.);
    let height = minimum(Orientation::Vertical, rect.width());
    pending.text_overflow = width > rect.width().ceil() || height > rect.height().ceil();
    // A caption can fit its own box but lose space to a parent's clip.
    // Don't flag clipping that only removes unused padding.
    pending.clipped_text = width.min(rect.width()) > visible.width().ceil()
        || height.min(rect.height()) > visible.height().ceil();
}

// Standard widgets often hide their internal FocusScope and Text from the
// accessibility tree. Attribute each finding to its nearest accessible owner.
#[derive(Default)]
struct Pending {
    focused: bool,
    text_overflow: bool,
    clipped_text: bool,
}

fn opacity_clip(item: &ItemRc, clip: LogicalRect) -> LogicalRect {
    if item
        .downcast::<Opacity>()
        .is_some_and(|o| o.as_pin_ref().opacity() <= 0.)
    {
        LogicalRect::zero()
    } else {
        clip
    }
}

fn child_clip(item: &ItemRc, clip: LogicalRect) -> LogicalRect {
    if item.borrow().as_ref().clips_children() {
        clip.intersection(&geometry(item)).unwrap_or_default()
    } else {
        clip
    }
}

impl Search<'_> {
    fn done(&self) -> bool {
        match self.query {
            Query::One(_) => self.found.len() >= 2,
            Query::Focused => !self.found.is_empty(),
            _ => false,
        }
    }

    fn visit(
        &mut self,
        item: &ItemRc,
        parent: Option<&Rc<Ancestor>>,
        clip: LogicalRect,
    ) -> Pending {
        let clip = opacity_clip(item, clip);
        let mut pending = Pending {
            focused: self.focus.as_ref() == Some(item),
            ..Pending::default()
        };
        if matches!(self.query, Query::Layout) {
            inspect_text(item, clip, &mut pending);
        }
        // Keep clipped items queryable even when entirely outside a viewport.
        if let Some(first) = item.first_child() {
            let path = Rc::new(Ancestor {
                identity: item.downgrade(),
                parent: parent.cloned(),
            });
            let child_clip = child_clip(item, clip);
            let mut child = Some(first);
            while let Some(next) = child {
                let descendant = self.visit(&next, Some(&path), child_clip);
                if self.done() {
                    return Pending::default();
                }
                pending.focused |= descendant.focused;
                pending.text_overflow |= descendant.text_overflow;
                pending.clipped_text |= descendant.clipped_text;
                child = next.next_sibling();
            }
        }
        if !item.is_accessible() {
            return pending;
        }
        let role = item.accessible_role();
        if role == Role::None {
            return pending;
        }
        let property = |key| item.accessible_string_property(key).unwrap_or_default();
        let matches = match self.query {
            Query::One(Selector::Id(id)) => property(Property::Id).as_str() == id,
            Query::One(Selector::Label(label)) => property(Property::Label).as_str() == label,
            Query::One(Selector::Role(expected)) => role == *expected,
            Query::AllByRole(expected) => role == expected,
            Query::Focused => pending.focused,
            Query::Layout => true,
        };
        if matches {
            let rect = geometry(item);
            self.found.push(Element {
                window: self.window.clone(),
                item: Match {
                    identity: item.downgrade(),
                    parent: parent.cloned(),
                    id: property(Property::Id),
                    label: property(Property::Label),
                    role,
                    bounds: bounds(rect),
                    visible: visible_bounds(rect, clip),
                    enabled: enabled(item),
                    focused: pending.focused,
                    selected: property(Property::ItemSelected) == "true",
                    checked: property(Property::Checked) == "true",
                    text_overflow: pending.text_overflow,
                    clipped_text: pending.clipped_text,
                },
            });
        }
        Pending::default()
    }
}
