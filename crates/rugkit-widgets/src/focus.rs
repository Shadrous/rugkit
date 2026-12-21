//! Moving keyboard focus from code.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rugkit_reactive::{Signal, effect, on_cleanup, signal};

use crate::tree::{FocusRequest, NodeId, WeakTreeHandle};
use crate::view::BuildCx;

/// Moves keyboard focus to a widget from code: a search field for a Find shortcut, the first
/// field of a form. Give it to a focusable widget with `.focus_handle(&handle)`. Clones refer
/// to the same widget.
///
/// ```
/// use rugkit_reactive::signal;
/// use rugkit_widgets::{FocusHandle, Harness, text_input};
///
/// let search = FocusHandle::new();
/// let query = signal(String::new());
/// let field = search.clone();
/// let mut h = Harness::new(move || text_input(query).focus_handle(&field));
///
/// search.focus();
/// h.type_text("jazz");
/// assert_eq!(query.get(), "jazz");
/// ```
#[derive(Clone)]
pub struct FocusHandle(Rc<Inner>);

struct Inner {
    widget: RefCell<Option<(WeakTreeHandle, NodeId)>>,
    /// A request made before the widget was built.
    early: Cell<Option<FocusRequest>>,
    focused: Signal<bool>,
}

impl std::fmt::Debug for FocusHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FocusHandle")
            .field("focused", &self.0.focused.get_untracked())
            .finish_non_exhaustive()
    }
}

impl Default for FocusHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl FocusHandle {
    /// A handle for a widget yet to be built.
    pub fn new() -> Self {
        Self(Rc::new(Inner {
            widget: RefCell::new(None),
            early: Cell::new(None),
            focused: signal(false),
        }))
    }

    /// Focuses the widget, as clicking it would. If it isn't built yet, it's focused once it
    /// is. Does nothing while the widget is disabled, hidden or behind an open dialog.
    pub fn focus(&self) {
        self.request(FocusRequest::Focus);
    }

    /// Focuses a text field and selects what's in it, so typing replaces it (what ⌘F does in
    /// most Mac apps). Other widgets are only focused.
    pub fn focus_and_select(&self) {
        self.request(FocusRequest::Select);
    }

    /// Takes focus away from the widget, if it has it.
    pub fn blur(&self) {
        self.0.early.set(None);
        if self.0.focused.get_untracked() {
            self.request(FocusRequest::Blur);
        }
    }

    /// Whether the widget has focus (reactive: reading it in a binding subscribes to it).
    pub fn is_focused(&self) -> bool {
        self.0.focused.get()
    }

    fn request(&self, request: FocusRequest) {
        let widget = self.0.widget.borrow();
        match widget
            .as_ref()
            .and_then(|(t, id)| Some((t.upgrade()?, *id)))
        {
            Some((tree, id)) => tree.with(|t| t.request_focus(id, request)),
            None => self.0.early.set(Some(request)),
        }
    }

    /// Ties the handle to a built widget, until the widget is removed.
    pub(crate) fn attach(&self, cx: &mut BuildCx, id: NodeId) {
        let early = self.0.early.take();
        let focused = cx.with_tree(|t| {
            if let Some(request) = early {
                t.request_focus(id, request);
            }
            t.nodes[id].interaction.as_ref().map(|i| i.focused)
        });
        *self.0.widget.borrow_mut() = Some((cx.tree.downgrade(), id));
        let Some(focused) = focused else { return };
        let mirror = self.0.focused;
        effect(move || mirror.set_if_changed(focused.get()));
        let inner = self.0.clone();
        on_cleanup(move || {
            let mut widget = inner.widget.borrow_mut();
            if widget.as_ref().is_some_and(|(_, current)| *current == id) {
                *widget = None;
                drop(widget);
                if inner.focused.is_alive() {
                    inner.focused.set_if_changed(false);
                }
            }
        });
    }
}
