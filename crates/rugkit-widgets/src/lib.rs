//! The rugkit view tree, implicit spring animations, theming, inspector and built-in widgets.
//!
//! Views are plain Rust builder chains. They're built **once** into a retained tree. After
//! that, reactive properties (closures that read signals) update exactly the nodes they
//! belong to. Containers with [`keyed`] children can add, reorder and remove views. Every
//! visual change springs to its new value automatically:
//!
//! ```no_run
//! use rugkit_reactive::signal;
//! use rugkit_widgets::{button, column, text};
//!
//! let count = signal(0);
//! let view = column((
//!     text(move || count.get().to_string()).size(64.0),
//!     button("Add one").on_click(move || count.update(|c| *c += 1)),
//! ))
//! .gap(16.0);
//! ```
//!
//! [`Ui`] hosts a tree in a window. Most apps go through the `rugkit` facade's `launch`.

mod async_rt;
mod canvas;
mod common;
mod controls;
mod floating;
mod focus;
#[cfg(test)]
mod gap_tests;
mod harness;
#[cfg(feature = "icons")]
pub mod icons;
#[cfg(feature = "images")]
pub mod images;
mod inspector;
mod keyed;
pub mod motion;
mod prop;
pub mod snapshot;
mod table;
mod text_input;
mod theme;
mod tree;
mod ui;
mod view;
mod widgets;

pub use async_rt::{Resource, ResourceState, resource, spawn};
pub use canvas::{CanvasView, HitRegions, canvas};
pub use controls::{
    Checkbox, ListScroll, Modal, Popover, Radio, RowPress, Scroll, Select, Slider, Tabs, Toggle,
    Tooltip, VirtualList, checkbox, modal, popover, radio, scroll, select, slider, tabs, toggle,
    tooltip, virtual_list,
};
pub use floating::{
    ContextItem, ContextMenu, PopoverAt, context_item, context_menu, context_separator, popover_at,
};
pub use focus::FocusHandle;
pub use harness::Harness;
#[cfg(feature = "icons")]
pub use icons::{Icon, IconName, icon};
pub use keyed::keyed;
pub use motion::{Animatable, Animated, Motion, Spring};
pub use prop::{IntoProp, Prop};
pub use rugkit_layout::{Align, Direction, Insets, Justify};
pub use rugkit_shell::{A11yAction, A11yId, A11yNode, A11yTree, Role};
pub use snapshot::{SnapshotOutcome, check_snapshot};
pub use table::{CellAlign, Column, SelectionMode, SortDirection, Table, table};
pub use theme::{Radii, Spacing, Theme, TypeScale, set_appearance, set_theme, theme};
pub use tree::NodeId;
pub use ui::Ui;
pub use view::{
    AnyView, BuildCx, Children, DirectionScope, ThemeScope, View, direction_scope, theme_scope,
};
pub use widgets::{
    Button, Image, ImageSource, Stack, Text, TextInput, button, column, grid, image, row, text,
    text_input, zstack,
};
