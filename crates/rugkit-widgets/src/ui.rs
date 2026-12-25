//! [`Ui`]: hosts a view tree in a window, routes input, focus, IME, accessibility and animations.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rugkit_layout::{Align, Justify, LayoutStyle, Length};
use rugkit_reactive::{Owner, Signal, Tracker, batch};
use rugkit_render::{Color, Painter, Point, Rect, Size, TextSystem};
use rugkit_shell::{
    A11yAction, A11yTree, App, FrameInfo, ImeEvent, ImeState, InputEvent, Key, Modifiers,
    PointerButton, Role, WakeHandle, WindowCommand, WindowSpec,
};

use crate::async_rt;
use crate::controls::paint_tooltip;
use crate::inspector::Inspector;
use crate::motion::{Animated, Motion};
use crate::text_input::{TextInputState, text_input_inner};
use crate::theme::{set_appearance, theme};
use crate::tree::{Content, FocusRequest, NodeId, PointerKind, TreeHandle};
use crate::view::{BuildCx, View};

/// Clipboard storage used by [`Ui`]: system clipboard in real windows, or in-memory in tests.
#[derive(Clone)]
pub(crate) enum Clipboard {
    System,
    Memory(Rc<RefCell<String>>),
}

impl Clipboard {
    fn get_text(&self) -> Option<String> {
        match self {
            Self::System => rugkit_shell::clipboard::get_text(),
            Self::Memory(buf) => {
                let s = buf.borrow();
                (!s.is_empty()).then(|| s.clone())
            }
        }
    }

    fn set_text(&self, text: &str) {
        match self {
            Self::System => {
                let _ = rugkit_shell::clipboard::set_text(text);
            }
            Self::Memory(buf) => {
                *buf.borrow_mut() = text.to_owned();
            }
        }
    }
}

type MenuHandler = Rc<dyn Fn(&str)>;
type RebuildFn = Box<dyn FnMut(&mut BuildCx) -> NodeId>;

/// A view tree hosted in a window. Implements [`App`], so it can be passed to
/// `rugkit_shell::run` (the `rugkit` facade's `launch` does this for you).
///
/// Frames are drawn only while something changes or animates. An idle window costs nothing.
pub struct Ui {
    pub(crate) tree: TreeHandle,
    /// Long-lived owner for application signal state (preserved across hot-reloads).
    state_owner: Owner,
    /// View-scoped owner disposed and recreated when a hot-reload patch arrives.
    view_owner: Owner,
    /// Asks for a frame when a signal read while painting the last one changes. Bindings cover
    /// what widgets are made of; this covers what painters read: list rows, table cells and
    /// images still loading.
    painted: Tracker,
    /// Optional reloadable view builder (for `cargo rugkit dev` hot-reload).
    rebuilder: Option<RebuildFn>,
    /// Set to `true` by the `subsecond` patch handler when a hot-patch lands.
    reload_pending: Arc<AtomicBool>,
    hovered: Option<NodeId>,
    captured: Option<NodeId>,
    focused: Option<NodeId>,
    modal_focus: Vec<(NodeId, Option<NodeId>)>,
    pointer_pos: Option<Point>,
    modifiers: Modifiers,
    editing_text: Option<TextSystem>,
    scale: f64,
    animating: bool,
    last_size: Option<Size>,
    background: Animated<Color>,
    bg_initialized: bool,
    commands: Vec<WindowCommand>,
    new_windows: Vec<WindowSpec>,
    clipboard: Clipboard,
    on_menu_action: Option<MenuHandler>,
    on_closing: Option<Rc<dyn Fn()>>,
    inspector: Inspector,
    inspector_allowed: bool,
}

impl std::fmt::Debug for Ui {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ui")
            .field("animating", &self.animating)
            .finish_non_exhaustive()
    }
}

impl Ui {
    /// Builds the view returned by `view` (centred in the window) under a fresh reactive owner.
    pub fn new<V: View>(view: impl FnOnce() -> V) -> Self {
        let tree = TreeHandle::new();
        let state_owner = Owner::new();
        let view_owner = state_owner.run(Owner::new);
        let root = view_owner.run(|| build_rooted(&tree, |cx| view().build(cx)));
        tree.with(|t| t.root = Some(root));
        let painted = state_owner.run(|| paint_tracker(&tree));
        Self {
            tree,
            state_owner,
            view_owner,
            painted,
            rebuilder: None,
            reload_pending: Arc::new(AtomicBool::new(false)),
            hovered: None,
            captured: None,
            focused: None,
            modal_focus: Vec::new(),
            pointer_pos: None,
            modifiers: Modifiers::default(),
            editing_text: None,
            scale: 1.0,
            animating: false,
            last_size: None,
            background: Animated::new(theme().background),
            bg_initialized: false,
            commands: Vec::new(),
            new_windows: Vec::new(),
            clipboard: Clipboard::System,
            on_menu_action: None,
            on_closing: None,
            inspector: Inspector::default(),
            inspector_allowed: cfg!(debug_assertions),
        }
    }

    /// Builds a hot-reloadable [`Ui`] whose signal state is created once by `init_state` and
    /// preserved across view rebuilds whenever a `subsecond` patch arrives (or [`Self::reload_view`]
    /// is called).
    pub fn new_reloadable<S, V>(
        init_state: impl FnOnce() -> S,
        mut build_view: impl FnMut(&S) -> V + 'static,
    ) -> Self
    where
        S: 'static,
        V: View,
    {
        let tree = TreeHandle::new();
        let state_owner = Owner::new();
        let state = state_owner.run(init_state);
        let mut rebuilder: RebuildFn = Box::new(move |cx| {
            #[cfg(feature = "hot-reload")]
            let view = subsecond::call(|| build_view(&state));
            #[cfg(not(feature = "hot-reload"))]
            let view = build_view(&state);
            view.build(cx)
        });
        let view_owner = state_owner.run(Owner::new);
        let root = view_owner.run(|| build_rooted(&tree, |cx| rebuilder(cx)));
        tree.with(|t| t.root = Some(root));
        let painted = state_owner.run(|| paint_tracker(&tree));

        let reload_pending = Arc::new(AtomicBool::new(false));
        #[cfg(feature = "hot-reload")]
        {
            let flag = reload_pending.clone();
            subsecond::register_handler(Arc::new(move || {
                flag.store(true, Ordering::SeqCst);
            }));
        }

        Self {
            tree,
            state_owner,
            view_owner,
            painted,
            rebuilder: Some(rebuilder),
            reload_pending,
            hovered: None,
            captured: None,
            focused: None,
            modal_focus: Vec::new(),
            pointer_pos: None,
            modifiers: Modifiers::default(),
            editing_text: None,
            scale: 1.0,
            animating: false,
            last_size: None,
            background: Animated::new(theme().background),
            bg_initialized: false,
            commands: Vec::new(),
            new_windows: Vec::new(),
            clipboard: Clipboard::System,
            on_menu_action: None,
            on_closing: None,
            inspector: Inspector::default(),
            inspector_allowed: cfg!(debug_assertions),
        }
    }

    /// Finishes completed background work on the UI thread (async results, a hot-reload
    /// patch), which may change signals and so mark the tree for a frame.
    fn apply_background_work(&mut self) {
        async_rt::drain_deliveries();
        if self.reload_pending.swap(false, Ordering::SeqCst) {
            self.reload_view();
        }
    }

    /// Rebuilds the view tree (if created with [`Self::new_reloadable`]) while preserving all
    /// signal state created in `init_state`.
    pub fn reload_view(&mut self) -> bool {
        let Some(rebuilder) = self.rebuilder.as_mut() else {
            return false;
        };
        self.hovered = None;
        self.captured = None;
        self.focused = None;
        self.modal_focus.clear();
        self.view_owner.dispose();
        self.tree.with(|t| t.clear());
        let new_owner = self.state_owner.run(Owner::new);
        let tree = self.tree.clone();
        let root = new_owner.run(|| build_rooted(&tree, |cx| rebuilder(cx)));
        self.view_owner = new_owner;
        self.tree.with(|t| {
            t.root = Some(root);
            t.mark_needs_frame();
        });
        true
    }

    /// Enables or disables the `⌘⌥I` in-app inspector (enabled by default in debug builds).
    pub fn inspector_enabled(mut self, enabled: bool) -> Self {
        self.inspector_allowed = enabled;
        self
    }

    /// Toggles the in-app inspector overlay.
    pub fn toggle_inspector(&mut self) {
        self.inspector.open = !self.inspector.open;
        self.tree.with(|t| t.mark_needs_frame());
    }

    /// Whether the in-app inspector overlay is currently open.
    pub fn inspector_open(&self) -> bool {
        self.inspector.open
    }

    /// Queues a new window to be opened on the shared UI thread.
    pub fn open_window(&mut self, spec: WindowSpec) {
        self.new_windows.push(spec);
        self.tree.with(|t| t.mark_needs_frame());
    }

    /// Registers a handler invoked when a native menu bar item is activated (by its item ID).
    pub fn on_menu_action(mut self, f: impl Fn(&str) + 'static) -> Self {
        self.on_menu_action = Some(Rc::new(f));
        self
    }

    /// Registers a handler that runs once when the window closes for good: its close button, the
    /// standard Quit menu item, or a quit from the Dock. Save state here. The handler must
    /// finish the work itself, since the process may end as soon as it returns.
    pub fn on_closing(mut self, f: impl Fn() + 'static) -> Self {
        self.on_closing = Some(Rc::new(f));
        self
    }

    pub(crate) fn with_memory_clipboard(mut self, buf: Rc<RefCell<String>>) -> Self {
        self.clipboard = Clipboard::Memory(buf);
        self
    }

    fn signals(&self, id: Option<NodeId>) -> Option<(Signal<bool>, Signal<bool>, Signal<bool>)> {
        let id = id?;
        self.tree.with(|t| {
            t.nodes
                .get(id)
                .and_then(|n| n.interaction.as_ref())
                .map(|i| (i.hovered, i.pressed, i.focused))
        })
    }

    fn dispatch_pointer(&self, id: NodeId, kind: PointerKind, window: Point) {
        let mods = self.modifiers;
        let hit = self.tree.with(|t| {
            if !matches!(kind, PointerKind::Leave | PointerKind::Cancel)
                && !t.allows_interaction(id)
            {
                return None;
            }
            let n = t.nodes.get(id)?;
            let handler = n.interaction.as_ref()?.on_pointer.clone()?;
            let (pos, rect) = t.pointer_geometry(id, window)?;
            Some((handler, pos, rect))
        });
        if let Some((handler, pos, rect)) = hit {
            batch(|| handler(kind, pos, rect, mods, window));
        }
    }

    fn dispatch_drag(&self, id: NodeId, point: Point) -> bool {
        let drag = self.tree.with(|t| {
            if !t.allows_interaction(id) {
                return None;
            }
            let handler = t.nodes.get(id)?.interaction.as_ref()?.on_drag.clone()?;
            let (pos, rect) = t.pointer_geometry(id, point)?;
            Some((handler, pos, rect))
        });
        if let Some((handler, pos, rect)) = drag {
            batch(|| handler(pos, rect));
            true
        } else {
            false
        }
    }

    fn set_hover(&mut self, target: Option<NodeId>) {
        if target == self.hovered {
            return;
        }
        let prev = self.hovered;
        let old = self.signals(self.hovered);
        let new = self.signals(target);
        self.hovered = target;
        batch(|| {
            if let Some((h, _, _)) = old {
                h.set_if_changed(false);
            }
            if let Some((h, _, _)) = new {
                h.set_if_changed(true);
            }
        });
        if let Some(prev_id) = prev {
            self.dispatch_pointer(
                prev_id,
                PointerKind::Leave,
                self.pointer_pos.unwrap_or(Point::ZERO),
            );
        }
    }

    fn focusable(&self, id: NodeId) -> bool {
        self.tree.with(|t| {
            t.allows_interaction(id)
                && (t.nodes[id].role == Some(Role::Dialog)
                    || t.nodes[id]
                        .interaction
                        .as_ref()
                        .is_some_and(|i| i.focusable))
        })
    }

    fn sync_modal(&mut self) {
        let (previous, active) = self.tree.with(|t| {
            let previous = t.active_modal;
            t.active_modal = t.front_modal();
            (previous, t.active_modal)
        });

        if previous != active {
            let restore = if let Some(active) = active {
                if let Some(index) = self.modal_focus.iter().position(|&(id, _)| id == active) {
                    let restore = self
                        .modal_focus
                        .get(index + 1)
                        .and_then(|&(_, focus)| focus);
                    self.modal_focus.truncate(index + 1);
                    restore
                } else {
                    self.modal_focus.push((active, self.focused));
                    None
                }
            } else {
                let restore = self.modal_focus.first().and_then(|&(_, focus)| focus);
                self.modal_focus.clear();
                restore
            };

            if let Some(captured) = self.captured.take() {
                self.dispatch_pointer(
                    captured,
                    PointerKind::Cancel,
                    self.pointer_pos.unwrap_or(Point::ZERO),
                );
                if let Some((_, pressed, _)) = self.signals(Some(captured)) {
                    pressed.set_if_changed(false);
                }
            }
            self.set_hover(None);
            let next = restore
                .filter(|&id| self.focusable(id))
                .or_else(|| active.and_then(|id| self.initial_modal_focus(id)));
            self.set_focus(next);
        } else if self.focused.is_some_and(|id| !self.focusable(id)) {
            self.set_focus(active.and_then(|id| self.initial_modal_focus(id)));
        }
        self.apply_focus_request();
    }

    /// Carries out the change of focus code asked for, if the widget can take it now.
    fn apply_focus_request(&mut self) {
        let Some((id, request)) = self.tree.with(|t| t.focus_request.take()) else {
            return;
        };
        if request == FocusRequest::Blur {
            if self.focused == Some(id) {
                self.set_focus(None);
            }
        } else if self.focusable(id) {
            self.set_focus(Some(id));
            if request == FocusRequest::Select {
                self.tree.with(|t| {
                    if let Content::TextInput(state) = &mut t.nodes[id].content {
                        state.select_all();
                    }
                });
            }
        }
    }

    fn initial_modal_focus(&self, backdrop: NodeId) -> Option<NodeId> {
        self.tree.with(|t| {
            t.focusable_nodes()
                .first()
                .copied()
                .or_else(|| t.nodes.get(backdrop)?.children.first().copied())
        })
    }

    fn set_focus(&mut self, target: Option<NodeId>) {
        let target = target.filter(|&id| self.focusable(id));
        if target == self.focused {
            return;
        }
        // Clear any uncommitted IME preedit when leaving a text input.
        if let Some(old_id) = self.focused {
            self.tree.with(|t| {
                if let Some(n) = t.nodes.get_mut(old_id)
                    && let Content::TextInput(state) = &mut n.content
                {
                    state.preedit = None;
                }
            });
        }
        let old = self.signals(self.focused);
        let new = self.signals(target);
        self.focused = target;
        batch(|| {
            if let Some((_, _, f)) = old {
                f.set_if_changed(false);
            }
            if let Some((_, _, f)) = new {
                f.set_if_changed(true);
            }
        });
        self.tree.with(|t| t.mark_needs_frame());
    }

    fn move_focus(&mut self, backwards: bool) {
        let list = self.tree.with(|t| t.focusable_nodes());
        if list.is_empty() {
            let active = self.tree.with(|t| t.active_modal);
            self.set_focus(active.and_then(|id| self.initial_modal_focus(id)));
            return;
        }
        let next = match self
            .focused
            .and_then(|f| list.iter().position(|&id| id == f))
        {
            None => {
                if backwards {
                    list[list.len() - 1]
                } else {
                    list[0]
                }
            }
            Some(idx) => {
                if backwards {
                    list[(idx + list.len() - 1) % list.len()]
                } else {
                    list[(idx + 1) % list.len()]
                }
            }
        };
        self.set_focus(Some(next));
    }

    fn activate_node(&mut self, id: NodeId) {
        let handler = self.tree.with(|t| {
            if !t.allows_interaction(id) {
                return None;
            }
            t.nodes
                .get(id)
                .and_then(|n| n.interaction.as_ref())
                .and_then(|i| i.on_click.clone())
        });
        if let Some(handler) = handler {
            batch(|| handler());
        }
    }

    fn handle_key_down(&mut self, key: &Key, modifiers: Modifiers, text: Option<&str>) {
        if self.inspector_allowed && self.inspector.handle_key(key, modifiers) {
            self.tree.with(|t| t.mark_needs_frame());
            return;
        }

        if *key == Key::Escape {
            let close = self.tree.with(|t| {
                let id = t.active_modal?;
                t.nodes[id].interaction.as_ref()?.on_key.clone()
            });
            if let Some(close) = close {
                batch(|| close(key, modifiers));
                return;
            }
        }

        // Tab / Shift+Tab always cycles focus.
        if *key == Key::Tab && !modifiers.ctrl && !modifiers.alt && !modifiers.meta {
            self.move_focus(modifiers.shift);
            return;
        }

        let Some(focused) = self.focused else { return };

        let (is_text_input, on_key) = self.tree.with(|t| {
            let n = t.nodes.get(focused);
            let ti = n.is_some_and(|n| matches!(n.content, Content::TextInput(_)));
            let ok = n
                .and_then(|n| n.interaction.as_ref())
                .and_then(|i| i.on_key.clone());
            (ti, ok)
        });

        if let Some(handler) = on_key
            && batch(|| handler(key, modifiers))
        {
            return;
        }

        if is_text_input {
            self.handle_text_input_key(focused, key, modifiers, text);
            return;
        }

        // Focused button/checkbox/switch/radio/tab: Enter or Space activates it.
        if matches!(key, Key::Enter | Key::Space) && modifiers.is_empty() {
            self.activate_node(focused);
        }
    }

    fn handle_text_input_key(
        &mut self,
        id: NodeId,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) {
        // The platform owns editing keys while an IME composition is active.
        if self.tree.with(|t| {
            matches!(&t.nodes[id].content, Content::TextInput(state) if state.preedit.is_some())
        }) {
            if *key == Key::Escape {
                self.edit_text_state(id, |s| s.preedit = None);
            }
            return;
        }

        // Handle clipboard & select-all shortcuts first (outside tree borrow when writing signals).
        if modifiers.command() && !modifiers.alt {
            if let Key::Character(c) = key {
                match c.to_ascii_lowercase().as_str() {
                    "a" => {
                        self.tree.with(|t| {
                            if let Some(n) = t.nodes.get_mut(id)
                                && let Content::TextInput(s) = &mut n.content
                            {
                                s.select_all();
                                t.mark_needs_frame();
                            }
                        });
                        return;
                    }
                    "c" => {
                        let sel = self.tree.with(|t| {
                            t.nodes.get(id).and_then(|n| match &n.content {
                                Content::TextInput(s) => Some(s.selected_text()),
                                _ => None,
                            })
                        });
                        if let Some(sel) = sel
                            && !sel.is_empty()
                        {
                            self.clipboard.set_text(&sel);
                        }
                        return;
                    }
                    "x" => {
                        let sel = self.tree.with(|t| {
                            t.nodes.get(id).and_then(|n| match &n.content {
                                Content::TextInput(s) => Some(s.selected_text()),
                                _ => None,
                            })
                        });
                        if let Some(sel) = sel
                            && !sel.is_empty()
                        {
                            self.clipboard.set_text(&sel);
                            self.mutate_text_input(id, |s| s.backspace());
                        }
                        return;
                    }
                    "v" => {
                        if let Some(paste) = self.clipboard.get_text() {
                            self.mutate_text_input(id, |s| s.insert_text(&paste));
                        }
                        return;
                    }
                    _ => {}
                }
            }
            if matches!(key, Key::ArrowLeft | Key::ArrowRight) {
                self.edit_text_state(id, |s| {
                    s.move_line_edge(*key == Key::ArrowRight, modifiers.shift)
                });
                return;
            }
        }

        match key {
            Key::Backspace => self.mutate_text_input(id, TextInputState::backspace),
            Key::Delete => self.mutate_text_input(id, TextInputState::delete_forward),
            Key::ArrowLeft => self.edit_text_state(id, |s| s.move_left(modifiers.shift)),
            Key::ArrowRight => self.edit_text_state(id, |s| s.move_right(modifiers.shift)),
            Key::Home | Key::End => {
                self.edit_text_state(id, |s| s.move_line_edge(*key == Key::End, modifiers.shift));
            }
            Key::ArrowUp | Key::ArrowDown => {
                let scale = self.scale;
                let shapes = self.editing_text.get_or_insert_with(TextSystem::new);
                self.tree.with(|t| {
                    if let Some(n) = t.nodes.get_mut(id)
                        && let Content::TextInput(state) = &mut n.content
                    {
                        state.move_vertical(*key == Key::ArrowDown, modifiers.shift, shapes, scale);
                        t.mark_needs_frame();
                    }
                });
            }
            Key::Enter => {
                let multiline = self.tree.with(|t| {
                    matches!(&t.nodes[id].content, Content::TextInput(state) if state.multiline)
                });
                if multiline && !modifiers.ctrl && !modifiers.meta && !modifiers.alt {
                    self.mutate_text_input(id, |s| s.insert_text("\n"));
                    return;
                }
                if multiline && (!modifiers.command() || modifiers.alt) {
                    return;
                }
                let submit = self.tree.with(|t| {
                    t.nodes.get(id).and_then(|n| match &n.content {
                        Content::TextInput(s) => {
                            s.on_submit.clone().map(|f| (f, s.value.get_untracked()))
                        }
                        _ => None,
                    })
                });
                if let Some((f, val)) = submit {
                    batch(|| f(val));
                }
            }
            Key::Escape => self.set_focus(None),
            Key::Space if !modifiers.ctrl && !modifiers.meta => {
                self.mutate_text_input(id, |s| s.insert_text(" "));
            }
            _ => {
                if !modifiers.ctrl && !modifiers.meta && !modifiers.alt {
                    let insert = text.or(match key {
                        Key::Character(s) => Some(s.as_str()),
                        _ => None,
                    });
                    if let Some(s) = insert
                        && !s.is_empty()
                        && !s.chars().all(char::is_control)
                    {
                        self.mutate_text_input(id, |st| st.insert_text(s));
                    }
                }
            }
        }
    }

    fn edit_text_state(&self, id: NodeId, f: impl FnOnce(&mut TextInputState)) {
        self.tree.with(|t| {
            if let Some(n) = t.nodes.get_mut(id)
                && let Content::TextInput(state) = &mut n.content
            {
                f(state);
                t.mark_needs_frame();
            }
        });
    }

    fn select_text_at(&mut self, id: NodeId, point: Point, extend: bool) {
        let scale = self.scale;
        self.tree.with(|t| {
            if !t.allows_interaction(id) {
                return;
            }
            let Some((point, frame)) = t.pointer_geometry(id, point) else {
                return;
            };
            let node = &mut t.nodes[id];
            if let Content::TextInput(state) = &mut node.content {
                let shapes = self.editing_text.get_or_insert_with(TextSystem::new);
                state.place_cursor(
                    point,
                    text_input_inner(frame, node.style.padding),
                    extend,
                    shapes,
                    scale,
                );
                t.mark_needs_frame();
            }
        });
    }

    /// Restores the extracted state before reactive effects from text changes can run.
    fn mutate_text_input(&mut self, id: NodeId, f: impl FnOnce(&mut TextInputState)) {
        let extracted = self.tree.with(|t| {
            let n = t.nodes.get_mut(id)?;
            match std::mem::replace(&mut n.content, Content::None) {
                Content::TextInput(state) => Some(state),
                other => {
                    n.content = other;
                    None
                }
            }
        });
        if let Some(mut state) = extracted {
            batch(|| {
                f(&mut state);
                self.tree.with(|t| {
                    if let Some(n) = t.nodes.get_mut(id) {
                        n.content = Content::TextInput(state);
                        t.mark_needs_frame();
                    }
                });
            });
        }
    }

    fn handle_ime(&mut self, ime: &ImeEvent) {
        let Some(focused) = self.focused else { return };
        match ime {
            ImeEvent::Enabled => {}
            ImeEvent::Preedit(text, range) => {
                self.edit_text_state(focused, |state| state.set_preedit(text, *range));
            }
            ImeEvent::Commit(text) => {
                self.mutate_text_input(focused, |s| {
                    s.preedit = None;
                    if !text.is_empty() {
                        s.insert_text(text);
                    }
                });
            }
            ImeEvent::Disabled => {
                self.edit_text_state(focused, |state| state.preedit = None);
            }
        }
    }
}

fn paint_tracker(tree: &TreeHandle) -> Tracker {
    let tree = tree.clone();
    Tracker::new(move || tree.with(|t| t.mark_needs_frame()))
}

fn build_rooted(tree: &TreeHandle, build_content: impl FnOnce(&mut BuildCx) -> NodeId) -> NodeId {
    let mut cx = BuildCx::new(tree.clone());
    let content = build_content(&mut cx);
    let root = cx.node(
        LayoutStyle {
            width: Length::Fraction(1.0),
            height: Length::Fraction(1.0),
            align: Align::Center,
            justify: Justify::Center,
            ..Default::default()
        },
        Content::None,
    );
    cx.set_children(root, vec![content]);
    root
}

impl App for Ui {
    fn attach(&mut self, wake: WakeHandle) {
        async_rt::register_waker(wake.clone());
        #[cfg(feature = "hot-reload")]
        {
            let flag = self.reload_pending.clone();
            let wake_cb = wake.clone();
            subsecond::register_handler(Arc::new(move || {
                flag.store(true, Ordering::SeqCst);
                wake_cb.wake();
            }));
        }
        self.tree.with(|t| t.waker = Some(wake));
    }

    fn event(&mut self, event: &InputEvent) {
        self.sync_modal();
        match event {
            InputEvent::PointerMove(p) => {
                self.pointer_pos = Some(*p);
                let target = self.tree.with(|t| t.hit_test(*p));
                self.set_hover(target);
                if let Some(captured) = self.captured {
                    self.select_text_at(captured, *p, true);
                    self.dispatch_pointer(captured, PointerKind::Move, *p);
                    if !self.dispatch_drag(captured, *p)
                        && let Some((_, pressed, _)) = self.signals(Some(captured))
                    {
                        pressed.set_if_changed(target == Some(captured));
                    }
                } else if let Some(id) = target {
                    self.dispatch_pointer(id, PointerKind::Move, *p);
                }
            }
            InputEvent::PointerDown(p, btn) => {
                self.pointer_pos = Some(*p);
                let (target, draggable) =
                    self.tree.with(|t| (t.hit_test(*p), t.is_draggable_at(*p)));
                self.set_hover(target);
                if *btn == PointerButton::Primary {
                    if target.is_some_and(|id| {
                        self.tree.with(|t| {
                            t.nodes
                                .get(id)
                                .and_then(|n| n.interaction.as_ref())
                                .is_some_and(|i| i.focusable)
                        })
                    }) || self.modal_focus.is_empty()
                    {
                        self.set_focus(target);
                    }
                    self.captured = target;
                    if let Some((_, pressed, _)) = self.signals(target) {
                        pressed.set(true);
                    } else if draggable {
                        self.commands.push(WindowCommand::DragWindow);
                    }
                }
                if *btn == PointerButton::Secondary
                    && let Some(handler) = self.tree.with(|t| t.context_at(*p))
                {
                    batch(|| handler(*p));
                }
                if let Some(id) = target {
                    self.dispatch_pointer(id, PointerKind::Down(*btn), *p);
                    if *btn == PointerButton::Primary {
                        self.select_text_at(id, *p, self.modifiers.shift);
                        self.dispatch_drag(id, *p);
                    }
                }
            }
            InputEvent::PointerUp(p, btn) => {
                self.pointer_pos = Some(*p);
                let target = self.tree.with(|t| t.hit_test(*p));
                if *btn == PointerButton::Primary {
                    let Some(captured) = self.captured.take() else {
                        return;
                    };
                    let inside = target == Some(captured);
                    self.dispatch_pointer(captured, PointerKind::Up(*btn, inside), *p);
                    if let Some((_, pressed, _)) = self.signals(Some(captured)) {
                        pressed.set_if_changed(false);
                    }
                    if inside {
                        self.activate_node(captured);
                    }
                } else if let Some(id) = target {
                    self.dispatch_pointer(id, PointerKind::Up(*btn, true), *p);
                }
            }
            InputEvent::PointerLeave => {
                self.pointer_pos = None;
                self.set_hover(None);
            }
            InputEvent::Scroll { delta, position } => {
                let target = self.tree.with(|t| t.scroll_target_at(*position));
                if let Some(id) = target {
                    let custom_scroll = self.tree.with(|t| {
                        t.nodes
                            .get(id)
                            .and_then(|n| n.interaction.as_ref())
                            .and_then(|i| i.on_scroll.clone())
                    });
                    if let Some(handler) = custom_scroll {
                        batch(|| handler(*delta));
                    } else {
                        self.tree.with(|t| {
                            if let Some(n) = t.nodes.get_mut(id) {
                                let next =
                                    (n.visual.scroll_y.target() - delta.y).clamp(0.0, n.scroll_max);
                                n.visual.scroll_y.set_target(next);
                                t.mark_needs_frame();
                            }
                        });
                    }
                }
            }
            InputEvent::KeyDown {
                key,
                modifiers,
                text,
                ..
            } => {
                self.modifiers = *modifiers;
                self.handle_key_down(key, *modifiers, text.as_deref());
            }
            InputEvent::KeyUp { modifiers, .. } => {
                self.modifiers = *modifiers;
            }
            InputEvent::Ime(ime) => self.handle_ime(ime),
            InputEvent::Focused(false) => {
                // Keep logical focus for when the window returns, but clear uncommitted preedit.
                if let Some(focused) = self.focused {
                    self.tree.with(|t| {
                        if let Some(n) = t.nodes.get_mut(focused)
                            && let Content::TextInput(s) = &mut n.content
                        {
                            s.preedit = None;
                        }
                    });
                }
            }
            InputEvent::AppearanceChanged(appearance) => {
                batch(|| set_appearance(*appearance));
                let bg = theme().background;
                if self.bg_initialized {
                    self.background.set_target(bg);
                } else {
                    self.background.snap(bg);
                }
                self.tree.with(|t| t.mark_needs_frame());
            }
            InputEvent::MenuAction(id) => {
                if let Some(handler) = self.on_menu_action.clone() {
                    batch(|| handler(id));
                }
            }
            _ => {}
        }
    }

    fn woken(&mut self) -> bool {
        self.apply_background_work();
        self.wants_frame()
    }

    fn draw(&mut self, painter: &mut Painter<'_>, frame: &FrameInfo) {
        self.apply_background_work();
        if self.tree.with(|t| t.needs_frame) {
            self.sync_modal();
        }
        // Clamp so a hitch can't fling springs across the screen; apply inspector slow-mo.
        let dt = frame.dt.as_secs_f64().min(1.0 / 20.0) * self.inspector.time_scale;
        let resized = self.last_size != Some(frame.size);
        self.last_size = Some(frame.size);
        self.scale = frame.scale;

        let target_bg = theme().background;
        if !self.bg_initialized {
            self.background.snap(target_bg);
            self.bg_initialized = true;
        } else {
            self.background.set_target(target_bg);
        }
        let bg_moving = self.background.step(
            dt,
            Motion::Spring(theme().color_spring),
            frame.reduce_motion,
        );

        let bg = self.background.value();
        if bg.a >= 0.999 {
            painter.set_clear_color(bg);
        } else {
            painter.fill_rect(Rect::from_origin_size(Point::ZERO, frame.size), 0.0, bg);
        }
        let focused = self.focused;
        let pointer_pos = self.pointer_pos;
        let tree = self.tree.clone();
        tree.with(|t| {
            t.update_layout(frame.size, resized, painter);
            self.animating = t.step(dt, frame.reduce_motion) || bg_moving;
            let paint = || self.painted.track(|| t.paint(painter, focused));
            #[cfg(feature = "images")]
            crate::images::drawing_frame(paint);
            #[cfg(not(feature = "images"))]
            paint();
            if let Some(pos) = pointer_pos
                && let Some((tip, anchor)) = t.tooltip_at(pos)
            {
                paint_tooltip(painter, &tip, anchor);
            }
            self.inspector.paint(painter, t, focused, frame);
            t.needs_frame = false;
        });
    }

    fn wants_frame(&self) -> bool {
        self.animating || self.tree.with(|t| t.needs_frame)
    }

    fn ime_state(&self) -> Option<ImeState> {
        let focused = self.focused?;
        self.tree.with(|t| {
            if !t.allows_interaction(focused) {
                return None;
            }
            let n = t.nodes.get(focused)?;
            match &n.content {
                Content::TextInput(s) => Some(ImeState {
                    enabled: true,
                    cursor_rect: t.window_rect(focused, s.cursor_rect),
                }),
                _ => None,
            }
        })
    }

    fn a11y_tree(&mut self) -> Option<A11yTree> {
        self.sync_modal();
        let size = self.last_size.unwrap_or_default();
        Some(self.tree.with(|t| t.a11y_tree(self.focused, size)))
    }

    fn a11y_action(&mut self, action: &A11yAction) {
        self.sync_modal();
        let id = match action {
            A11yAction::Click(id)
            | A11yAction::Focus(id)
            | A11yAction::Blur(id)
            | A11yAction::SetValue(id, _)
            | A11yAction::ReplaceSelectedText(id, _) => NodeId::from_a11y(*id),
        };
        if !self.tree.with(|t| t.allows_interaction(id)) {
            return;
        }
        match action {
            A11yAction::Click(_) => {
                if self.focusable(id) {
                    self.set_focus(Some(id));
                    self.activate_node(id);
                }
            }
            A11yAction::Focus(_) if self.focusable(id) => self.set_focus(Some(id)),
            A11yAction::Blur(_) if self.focused == Some(id) => self.set_focus(None),
            A11yAction::SetValue(_, value) => {
                self.mutate_text_input(id, |s| s.set_value(value.clone()));
            }
            A11yAction::ReplaceSelectedText(_, value) => {
                self.mutate_text_input(id, |s| s.insert_text(value));
            }
            _ => {}
        }
    }

    fn closing(&mut self) {
        if let Some(handler) = self.on_closing.take() {
            batch(|| handler());
        }
    }

    fn take_commands(&mut self) -> Vec<WindowCommand> {
        std::mem::take(&mut self.commands)
    }

    fn take_new_windows(&mut self) -> Vec<WindowSpec> {
        std::mem::take(&mut self.new_windows)
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        self.view_owner.dispose();
        self.state_owner.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{button, column, text};
    use rugkit_reactive::signal;
    use rugkit_render::{Canvas, Point};
    use rugkit_shell::{Appearance, FrameStats, InputEvent};
    use std::time::Duration;

    fn frame(size: Size, dt: f64, reduce_motion: bool) -> FrameInfo {
        FrameInfo {
            size,
            scale: 2.0,
            time: Duration::ZERO,
            dt: Duration::from_secs_f64(dt),
            stats: FrameStats::default(),
            reduce_motion,
            appearance: Appearance::default(),
        }
    }

    fn draw(ui: &mut Ui, canvas: &mut Canvas, dt: f64) {
        let mut p = canvas.begin_frame(2.0);
        ui.draw(&mut p, &frame(Size::new(400.0, 300.0), dt, false));
    }

    /// Draws until every animation settles; returns how many frames that took.
    fn settle(ui: &mut Ui, canvas: &mut Canvas) -> usize {
        let mut frames = 0;
        loop {
            draw(ui, canvas, 1.0 / 120.0);
            frames += 1;
            if !ui.wants_frame() {
                return frames;
            }
            assert!(frames < 2000, "animations never settled");
        }
    }

    fn button_node(ui: &Ui) -> NodeId {
        ui.tree.with(|t| {
            t.nodes
                .iter()
                .find(|(_, n)| n.interaction.is_some())
                .map(|(id, _)| id)
                .expect("a button exists")
        })
    }

    #[test]
    fn click_updates_state_text_and_animates_then_idles() {
        let count = signal(0);
        let mut ui = Ui::new(move || {
            column((
                text(move || count.get().to_string()).size(40.0),
                button("Add").on_click(move || count.update(|c| *c += 1)),
            ))
        });
        let mut canvas = Canvas::new();
        settle(&mut ui, &mut canvas);
        assert!(!ui.wants_frame(), "idle UI must not request frames");

        let id = button_node(&ui);
        let center = ui.tree.with(|t| t.nodes[id].visual.frame.target().center());

        ui.event(&InputEvent::PointerMove(center));
        assert!(ui.wants_frame(), "hover must schedule a frame");
        let rest = 6.0;
        let hover_elevation = ui.tree.with(|t| t.nodes[id].visual.elevation.target());
        assert!(hover_elevation > rest, "hover lifts the button");

        ui.event(&InputEvent::PointerDown(center, PointerButton::Primary));
        let pressed_scale = ui.tree.with(|t| t.nodes[id].visual.scale.target());
        assert!(pressed_scale < 1.0, "press squashes the button");

        ui.event(&InputEvent::PointerUp(center, PointerButton::Primary));
        assert_eq!(count.get_untracked(), 1);

        let label = ui.tree.with(|t| {
            t.nodes
                .values()
                .find_map(|n| match &n.content {
                    Content::Text { text, .. } if text.chars().all(|c| c.is_ascii_digit()) => {
                        Some(text.clone())
                    }
                    _ => None,
                })
                .expect("count label")
        });
        assert_eq!(label, "1");

        let frames = settle(&mut ui, &mut canvas);
        assert!(
            frames > 5,
            "springs should take several frames, took {frames}"
        );
        assert!(!ui.wants_frame());
    }

    /// Layout is skipped when changed text measures the same. Whatever texts came before, every
    /// frame must end up where a new UI showing only the last ones puts it.
    #[test]
    fn changed_text_lays_out_like_a_new_ui() {
        use crate::{Stack, row};

        fn view(texts: [Signal<String>; 4]) -> Stack {
            let [a, b, c, d] = texts;
            column((
                row((
                    text(move || a.get()).tabular_numbers(),
                    button("Between"),
                    text(move || b.get()).elide().fill_width(),
                ))
                .gap(8.0)
                .fill_width(),
                row((text(move || c.get()).size(20.0), button("End"))),
                column((text(move || d.get()), button("Below"))).width(140.0),
            ))
        }
        let targets = |ui: &Ui| {
            ui.tree.with(|t| {
                let mut frames = Vec::new();
                let mut stack = vec![t.root.unwrap()];
                while let Some(id) = stack.pop() {
                    frames.push(t.nodes[id].visual.frame.target());
                    stack.extend(&t.nodes[id].children);
                }
                frames
            })
        };
        // The last two are as wide as each other but wrap differently.
        const TEXTS: [&str; 12] = [
            "1:23",
            "1:24",
            "11:24",
            "",
            "a",
            "Two words",
            "words Two",
            "A much longer text that wraps onto several lines",
            "A much longer line that wraps onto several texts",
            "x\ny",
            "mmmmmm i mmmmmm i mmmmmm i",
            "mmmmmm mmmmmm mmmmmm i i i",
        ];
        fn settle_at(ui: &mut Ui, canvas: &mut Canvas, size: Size) {
            loop {
                ui.draw(
                    &mut canvas.begin_frame(2.0),
                    &frame(size, 1.0 / 60.0, false),
                );
                if !ui.wants_frame() {
                    break;
                }
            }
        }
        let texts = [0; 4].map(|_| signal(String::from(TEXTS[0])));
        let mut ui = Ui::new(move || view(texts));
        let mut canvas = Canvas::new();
        let mut size = Size::new(400.0, 300.0);
        settle_at(&mut ui, &mut canvas, size);
        let mut random = 12345_u32;
        let mut below = |n: usize| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (random >> 16) as usize % n
        };
        for step in 0..200 {
            // Usually one text, now and then several at once, or none and only a resize.
            for _ in 0..[1, 1, 2, 3, 0][below(5)] {
                texts[below(4)].set(TEXTS[below(TEXTS.len())].into());
            }
            // Resizing makes layout ask about more and more widths. Several resizes in a row
            // exceed what a node remembers.
            for _ in 0..[0, 0, 0, 1, 40][below(5)] {
                size = Size::new(150.0 + below(300) as f64, 300.0);
                settle_at(&mut ui, &mut canvas, size);
            }
            settle_at(&mut ui, &mut canvas, size);

            let same = texts.map(|t| signal(t.get_untracked()));
            let mut fresh = Ui::new(move || view(same));
            settle_at(&mut fresh, &mut Canvas::new(), size);
            let now = texts.map(|t| t.get_untracked());
            assert_eq!(
                targets(&ui),
                targets(&fresh),
                "step {step}: {now:?}, {size:?}"
            );
        }

        // A clock with tabular digits is laid out once, however long it ticks.
        texts[0].set("1:23".into());
        settle_at(&mut ui, &mut canvas, size);
        let layouts = ui.tree.with(|t| t.layouts);
        for second in 24..60 {
            texts[0].set(format!("1:{second}"));
            settle_at(&mut ui, &mut canvas, size);
        }
        assert_eq!(ui.tree.with(|t| t.layouts), layouts);
    }

    /// Two texts of the same size on one line can wrap differently. Layout must run again for
    /// them, however many wide windows it saw first and whatever else changed in that frame.
    #[test]
    fn text_that_wraps_differently_is_laid_out_again() {
        const BEFORE: &str = "mmmmmm i mmmmmm i mmmmmm i";
        const AFTER: &str = "mmmmmm mmmmmm mmmmmm i i i";
        let height = |ui: &mut Ui, clock: &str, value: &str, widths: &[f64]| {
            let (clock, value) = (clock.to_string(), value.to_string());
            for &width in widths {
                let mut canvas = Canvas::new();
                ui.draw(
                    &mut canvas.begin_frame(2.0),
                    &frame(Size::new(width, 300.0), 1.0, false),
                );
            }
            ui.tree.with(|t| {
                let find = |wanted: &str| {
                    let mut nodes = t.nodes.values();
                    let node = nodes.find(
                        |n| matches!(&n.content, Content::Text { text, .. } if text == wanted),
                    );
                    node.unwrap().visual.frame.target()
                };
                assert!(find(&clock).height() > 0.0);
                find(&value).height()
            })
        };
        let build = |clock: Signal<String>, value: Signal<String>| {
            Ui::new(move || {
                column((
                    text(move || clock.get()).tabular_numbers(),
                    text(move || value.get()).fill_width(),
                ))
                .fill_width()
            })
        };
        let new = |clock: &str, value: &str, width: f64| {
            let mut ui = build(signal(clock.into()), signal(value.into()));
            height(&mut ui, clock, value, &[width])
        };
        assert_eq!(new("1:23", BEFORE, 400.0), new("1:23", AFTER, 400.0));
        let narrow = (60..300)
            .map(f64::from)
            .find(|&w| new("1:23", BEFORE, w) != new("1:23", AFTER, w))
            .expect("the texts wrap differently somewhere");

        // Few or many wide windows before the narrow one.
        for wide in [1, 60] {
            let (clock, value) = (signal(String::from("1:23")), signal(BEFORE.to_string()));
            let mut ui = build(clock, value);
            let widths: Vec<_> = (0..wide)
                .map(|i| 400.0 + f64::from(i))
                .chain([narrow])
                .collect();
            height(&mut ui, "1:23", BEFORE, &widths);
            clock.set("1:24".into());
            value.set(AFTER.into());
            let got = height(&mut ui, "1:24", AFTER, &[narrow]);
            assert_eq!(got, new("1:24", AFTER, narrow), "after {wide} wide windows");
            // The other way round: whichever of the two texts is looked at first.
            value.set(BEFORE.into());
            clock.set("1:25".into());
            let got = height(&mut ui, "1:25", BEFORE, &[narrow]);
            assert_eq!(
                got,
                new("1:25", BEFORE, narrow),
                "after {wide} wide windows"
            );
        }
    }

    /// A hidden window draws nothing, but its clocks go on ticking.
    #[test]
    fn text_that_changes_without_frames_is_remembered_once() {
        use crate::keyed;

        let rows = signal(vec![1]);
        let time = signal(0);
        let clock = move || text(move || time.get().to_string());
        let mut ui = Ui::new(move || {
            column((
                clock(),
                column(keyed(move || rows.get(), |row| *row, move |_| clock())),
            ))
        });
        settle(&mut ui, &mut Canvas::new());
        for second in 1..1000 {
            time.set(second);
        }
        assert_eq!(ui.tree.with(|t| t.changed_text.len()), 2);
        rows.set(vec![]);
        assert_eq!(ui.tree.with(|t| t.changed_text.len()), 1);
    }

    #[test]
    fn release_outside_does_not_click() {
        let clicks = signal(0);
        let mut ui = Ui::new(move || button("Go").on_click(move || clicks.update(|c| *c += 1)));
        let mut canvas = Canvas::new();
        settle(&mut ui, &mut canvas);
        let id = button_node(&ui);
        let center = ui.tree.with(|t| t.nodes[id].visual.frame.target().center());
        ui.event(&InputEvent::PointerDown(center, PointerButton::Primary));
        ui.event(&InputEvent::PointerMove(Point::new(1.0, 1.0)));
        let pressed = ui.tree.with(|t| t.nodes[id].visual.scale.target());
        assert_eq!(pressed, 1.0, "dragging off releases the pressed look");
        ui.event(&InputEvent::PointerUp(
            Point::new(1.0, 1.0),
            PointerButton::Primary,
        ));
        assert_eq!(clicks.get_untracked(), 0);
    }

    #[test]
    fn hit_testing_uses_animated_frames_and_nested_paint_coordinates() {
        use rugkit_render::Vec2;

        let clicked = signal(None);
        let mut ui = Ui::new(move || {
            column((crate::canvas(|_, _| {})
                .width(60.0)
                .height(50.0)
                .on_click(move |point| clicked.set(Some(point))),))
            .scale(1.5)
        });
        let mut canvas = Canvas::new();
        settle(&mut ui, &mut canvas);
        let id = button_node(&ui);
        ui.tree.with(|t| {
            let node = &mut t.nodes[id];
            let target = node.visual.frame.target().translate(Vec2::new(100.0, 0.0));
            node.visual.frame.set_target(target);
            node.visual.lift.snap(-12.0);
        });
        draw(&mut ui, &mut canvas, 1.0 / 120.0);
        let (position, future) = ui.tree.with(|t| {
            let node = &t.nodes[id];
            let transform = t.window_transform(id).unwrap();
            let frame = node.visual.frame.value();
            let position = transform.apply(Point::new(frame.x0 + 5.0, frame.y0 + 7.0));
            let future = transform.apply(node.visual.frame.target().center());
            assert_eq!(t.hit_test(position), Some(id));
            assert!(
                t.hit_test(future).is_none(),
                "future geometry does not take clicks"
            );
            (position, future)
        });

        ui.event(&InputEvent::PointerDown(position, PointerButton::Primary));
        ui.event(&InputEvent::PointerUp(position, PointerButton::Primary));
        let local = clicked.get_untracked().unwrap();
        assert!((local.x - 5.0).abs() < 1e-6 && (local.y - 7.0).abs() < 1e-6);

        clicked.set(None);
        ui.event(&InputEvent::PointerDown(future, PointerButton::Primary));
        ui.event(&InputEvent::PointerUp(future, PointerButton::Primary));
        assert!(clicked.get_untracked().is_none());
    }

    #[test]
    fn layout_changes_animate_and_reduce_motion_snaps() {
        let wide = signal(false);
        let mut ui = Ui::new(move || {
            column((button("x"),)).width(move || if wide.get() { 300.0 } else { 100.0 })
        });
        let mut canvas = Canvas::new();
        settle(&mut ui, &mut canvas);
        let root_child = ui.tree.with(|t| t.nodes[t.root.unwrap()].children[0]);

        wide.set(true);
        draw(&mut ui, &mut canvas, 1.0 / 120.0);
        let mid = ui
            .tree
            .with(|t| t.nodes[root_child].visual.frame.value().width());
        assert!(mid > 100.0 && mid < 300.0, "width springs, got {mid}");
        settle(&mut ui, &mut canvas);

        wide.set(false);
        let mut p = canvas.begin_frame(2.0);
        ui.draw(&mut p, &frame(Size::new(400.0, 300.0), 1.0 / 120.0, true));
        let snapped = ui
            .tree
            .with(|t| t.nodes[root_child].visual.frame.value().width());
        assert_eq!(snapped, 100.0, "reduce motion snaps geometry");
    }
}
