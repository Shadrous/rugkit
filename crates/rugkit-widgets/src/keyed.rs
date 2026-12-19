use std::cell::Cell;
use std::collections::HashMap;
use std::collections::hash_map::Entry as MapEntry;
use std::hash::Hash;
use std::rc::Rc;

use rugkit_reactive::{Owner, Signal, batch, effect, signal, untrack};

use crate::tree::NodeId;
use crate::view::{BuildCx, Children, View};

/// Builds reactive children that keep their widget identity as items move.
///
/// Pass the result to [`column`](crate::column), [`row`](crate::row),
/// [`grid`](crate::grid) or [`zstack`](crate::zstack). The `items` closure tracks
/// the collection's signals. `key` should return a stable identity for each item,
/// even when its position or fields change. If a key repeats, the first item wins.
///
/// `view` runs once per key while that key is present. Its signal receives the
/// latest item value. Read it in reactive widget properties, and write edits
/// back to the source collection. Signals and effects created by the row
/// builder belong to that row and are disposed when its key leaves the list.
/// Inserting the same key again builds a fresh view.
///
/// ```
/// use rugkit_reactive::signal;
/// use rugkit_widgets::{column, keyed, text};
///
/// let tasks = signal(vec![(1, String::from("Draft")), (2, String::from("Review"))]);
/// let list = column(keyed(
///     move || tasks.get(),
///     |task| task.0,
///     |task| text(move || task.with(|(_, title)| title.clone())),
/// )).gap(8.0);
/// tasks.update(|tasks| tasks.reverse());
/// ```
pub fn keyed<T, K, V>(
    items: impl Fn() -> Vec<T> + 'static,
    key: impl Fn(&T) -> K + 'static,
    view: impl Fn(Signal<T>) -> V + 'static,
) -> impl Children
where
    T: PartialEq + 'static,
    K: Eq + Hash + 'static,
    V: View,
{
    Keyed { items, key, view }
}

struct Keyed<Items, Key, Build> {
    items: Items,
    key: Key,
    view: Build,
}

struct Entry<T: 'static> {
    id: NodeId,
    owner: Owner,
    value: Signal<T>,
    absolute_fill: bool,
}

impl<T, K, V, Items, Key, Build> Keyed<Items, Key, Build>
where
    T: PartialEq + 'static,
    K: Eq + Hash,
    V: View,
    Items: Fn() -> Vec<T>,
    Key: Fn(&T) -> K,
    Build: Fn(Signal<T>) -> V,
{
    fn build_entries(
        &self,
        cx: &mut BuildCx,
        items: Vec<T>,
        previous: &mut HashMap<K, Entry<T>>,
        current: &mut HashMap<K, Entry<T>>,
    ) -> Vec<(NodeId, bool)> {
        let mut children = Vec::with_capacity(items.len());
        for item in items {
            let key = (self.key)(&item);
            if let MapEntry::Vacant(slot) = current.entry(key) {
                let entry = if let Some(entry) = previous.remove(slot.key()) {
                    entry.value.set_if_changed(item);
                    entry
                } else {
                    let owner = Owner::new();
                    owner.run(|| {
                        let value = signal(item);
                        let id = (self.view)(value).build(cx);
                        let absolute_fill = cx.with_tree(|tree| tree.nodes[id].style.absolute_fill);
                        Entry {
                            id,
                            owner,
                            value,
                            absolute_fill,
                        }
                    })
                };
                children.push((entry.id, entry.absolute_fill));
                slot.insert(entry);
            }
        }
        children
    }
}

impl<T, K, V, Items, Key, Build> Children for Keyed<Items, Key, Build>
where
    T: PartialEq + 'static,
    K: Eq + Hash + 'static,
    V: View,
    Items: Fn() -> Vec<T> + 'static,
    Key: Fn(&T) -> K + 'static,
    Build: Fn(Signal<T>) -> V + 'static,
{
    fn build_children(self, cx: &mut BuildCx) -> Vec<NodeId> {
        let items = (self.items)();
        untrack(|| {
            self.build_entries(cx, items, &mut HashMap::new(), &mut HashMap::new())
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        })
    }

    fn mount_children(self, cx: &mut BuildCx, parent: NodeId, overlay: bool) {
        let mut cx = BuildCx {
            tree: cx.tree.clone(),
            theme_getter: cx.theme_getter(),
            direction: cx.direction,
        };
        let list_owner = Owner::new();
        // On teardown, stop reconciliation before any row cleanup can change the source.
        let effect_owner = list_owner.run(Owner::new);
        let mut previous = HashMap::new();
        let keyed = Rc::new(self);
        effect_owner.run(|| {
            batch(|| {
                // Keep source tracking separate from tree updates so row cleanup can write to
                // the source without notifying an effect that is already running.
                let pending = signal(Cell::new(None));
                let source = keyed.clone();
                effect(move || pending.set(Cell::new(Some((source.items)()))));
                effect(move || {
                    let Some(items) = pending.with(Cell::take) else {
                        return;
                    };
                    untrack(|| {
                        let mut current = HashMap::with_capacity(items.len());
                        let children = list_owner.run(|| {
                            keyed.build_entries(&mut cx, items, &mut previous, &mut current)
                        });
                        let removed = cx.with_tree(|tree| {
                            let ids = children.iter().map(|&(id, _)| id);
                            if !ids.clone().eq(tree.nodes[parent].children.iter().copied()) {
                                if overlay {
                                    for (index, &(id, absolute_fill)) in children.iter().enumerate()
                                    {
                                        tree.update_style(id, |style| {
                                            style.absolute_fill = absolute_fill || index != 0;
                                        });
                                    }
                                }
                                tree.set_children(parent, ids.collect());
                                tree.mark_needs_frame();
                            }
                            let mut removed = Vec::new();
                            for entry in previous.values() {
                                tree.remove_subtree(entry.id, &mut removed);
                            }
                            removed
                        });
                        for entry in previous.values() {
                            entry.owner.dispose();
                        }
                        previous = current;
                        drop(removed);
                    });
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use rugkit_reactive::on_cleanup;
    use rugkit_shell::{A11yAction, InputEvent, Key, Modifiers, PointerButton, Role};

    use super::*;
    use crate::{Harness, button, column, row, text, text_input};

    #[test]
    fn reorder_keeps_focus_selection_and_row_state_while_values_update() {
        let tasks = signal(vec![(1, "Alpha"), (2, "Beta")]);
        let builds = Rc::new(Cell::new(0));
        let row_builds = builds.clone();
        let mut app = Harness::new(move || {
            column(keyed(
                move || tasks.get(),
                |task| task.0,
                move |task| {
                    row_builds.set(row_builds.get() + 1);
                    let (id, title) = task.get_untracked();
                    let draft = signal(title.to_owned());
                    row((
                        text_input(draft).a11y_label(format!("Task {id}")),
                        text(move || task.with(|&(_, title)| title.to_owned())),
                    ))
                },
            ))
        });
        let alpha = app.find(Role::TextInput, "Task 1").unwrap().id;
        let beta = app.find(Role::TextInput, "Task 2").unwrap().id;
        app.a11y_action(A11yAction::Focus(beta));
        app.press_key_with(
            Key::Character("a".into()),
            Modifiers {
                meta: true,
                ..Modifiers::default()
            },
        );
        app.type_text("Draft");
        app.press_key_with(
            Key::Character("a".into()),
            Modifiers {
                meta: true,
                ..Modifiers::default()
            },
        );

        tasks.set(vec![(2, "Renamed"), (3, "Gamma"), (1, "Alpha")]);
        assert!(app.wants_frame());
        app.settle();

        let inputs = app.by_role(Role::TextInput);
        assert_eq!(inputs[0].id, beta);
        assert_eq!(inputs[0].value.as_deref(), Some("Draft"));
        assert_eq!(inputs[2].id, alpha);
        assert_eq!(app.focused().unwrap().id, beta);
        assert!(app.find(Role::Label, "Renamed").is_some());
        assert!(app.find(Role::Label, "Beta").is_none());
        assert_eq!(builds.get(), 3);

        app.type_text("X");
        assert_eq!(
            app.focused().unwrap().value.as_deref(),
            Some("X"),
            "the selection survived moving the focused field"
        );
        app.press_key(Key::Tab);
        assert_eq!(app.focused().unwrap().label.as_deref(), Some("Task 3"));
    }

    #[test]
    fn removing_focused_row_disposes_nested_owners_and_invalidates_old_node_ids() {
        let keys = signal(vec![1, 2]);
        let handles = Rc::new(RefCell::new(Vec::new()));
        let row_handles = handles.clone();
        let clicks = Rc::new(Cell::new(0));
        let row_clicks = clicks.clone();
        let mut app = Harness::new(move || {
            column(keyed(
                move || keys.get(),
                |id| *id,
                move |id| {
                    let id = id.get_untracked();
                    let row_handles = row_handles.clone();
                    let row_clicks = row_clicks.clone();
                    column(keyed(
                        move || vec![id],
                        |id| *id,
                        move |_| {
                            let local = signal(id);
                            row_handles.borrow_mut().push(local);
                            let clicks = row_clicks.clone();
                            button(format!("Task {id}")).on_click(move || {
                                clicks.set(clicks.get() + local.get_untracked());
                            })
                        },
                    ))
                },
            ))
        });
        let first = app.find(Role::Button, "Task 1").unwrap();
        let point = first.bounds.center();
        app.send(InputEvent::PointerDown(point, PointerButton::Primary));
        assert_eq!(app.focused().unwrap().id, first.id);

        keys.set(vec![2]);
        app.settle();
        assert!(app.focused().is_none());
        assert!(app.find(Role::Button, "Task 1").is_none());
        assert!(!handles.borrow()[0].is_alive());
        assert!(handles.borrow()[1].is_alive());
        app.send(InputEvent::PointerUp(point, PointerButton::Primary));
        app.a11y_click(first.id);
        assert_eq!(clicks.get(), 0);

        keys.set(vec![2, 1]);
        app.settle();
        assert_ne!(app.find(Role::Button, "Task 1").unwrap().id, first.id);
        assert!(handles.borrow()[2].is_alive());
        app.press_key(Key::Tab);
        assert_eq!(app.focused().unwrap().label.as_deref(), Some("Task 2"));
        drop(app);
        assert!(handles.borrow().iter().all(|handle| !handle.is_alive()));
    }

    #[test]
    fn duplicates_use_first_item_and_cleanup_can_update_the_source() {
        let items = signal(vec![(1, "First"), (1, "Duplicate")]);
        let mut app = Harness::new(move || {
            column(keyed(
                move || items.get(),
                |item| item.0,
                move |item| {
                    on_cleanup(move || items.set(vec![(2, "Cleanup")]));
                    text(move || item.with(|&(_, label)| label.to_owned()))
                },
            ))
        });
        let labels = app.by_role(Role::Label);
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].label.as_deref(), Some("First"));

        items.set(vec![(1, "Changed"), (1, "Duplicate")]);
        assert_eq!(app.find(Role::Label, "Changed").unwrap().id, labels[0].id);
        items.set(Vec::new());
        assert!(app.find(Role::Label, "Cleanup").is_some());
        drop(app);
        assert_eq!(items.get(), vec![(2, "Cleanup")]);
    }
}
