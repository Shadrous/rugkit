//! Editable tasks with stable widget identity as their order changes.
//!
//! Run with `cargo run --release --example keyed_tasks`.

use rugkit::prelude::*;

#[derive(Clone, PartialEq)]
struct Task {
    id: usize,
    title: String,
}

fn main() -> Result<(), rugkit::Error> {
    rugkit::launch(
        WindowOptions {
            title: "Task order".into(),
            size: Size::new(600.0, 420.0),
            ..WindowOptions::default()
        },
        || {
            let tasks = signal(vec![
                Task {
                    id: 1,
                    title: "Review the outline".into(),
                },
                Task {
                    id: 2,
                    title: "Send feedback".into(),
                },
                Task {
                    id: 3,
                    title: "Schedule the next review".into(),
                },
            ]);
            let next_id = signal(4);

            column((
                text("Task order").size(26.0).weight(FontWeight::BOLD),
                text("Press Return in a task to save it and move it to the top.")
                    .size(14.0)
                    .color(|| theme().ink_soft),
                scroll(
                    column(keyed(
                        move || tasks.get(),
                        |task| task.id,
                        move |task| {
                            let (id, title) = task.with_untracked(|t| (t.id, t.title.clone()));
                            let draft = signal(title);
                            row((
                                text_input(draft)
                                    .width(260.0)
                                    .a11y_label(format!("Task {id}"))
                                    .on_submit(move |title| {
                                        tasks.update(|tasks| {
                                            if let Some(index) =
                                                tasks.iter().position(|task| task.id == id)
                                            {
                                                let mut task = tasks.remove(index);
                                                task.title = title;
                                                tasks.insert(0, task);
                                            }
                                        });
                                    }),
                                text(move || {
                                    if task.with(|task| task.title == draft.get()) {
                                        String::from("Saved")
                                    } else {
                                        String::from("Edited")
                                    }
                                })
                                .size(13.0)
                                .width(58.0)
                                .color(|| theme().ink_soft),
                                button("Remove")
                                    .secondary()
                                    .a11y_label(format!("Remove task {id}"))
                                    .on_click(move || {
                                        tasks.update(|tasks| tasks.retain(|task| task.id != id))
                                    }),
                            ))
                            .gap(10.0)
                        },
                    ))
                    .gap(12.0)
                    .align(Align::Start),
                )
                .width(488.0)
                .height(250.0),
                button("Add task").on_click(move || {
                    let id = next_id.get_untracked();
                    next_id.set(id + 1);
                    tasks.update(|tasks| {
                        tasks.push(Task {
                            id,
                            title: format!("New task {id}"),
                        })
                    });
                }),
            ))
            .padding(24.0)
            .gap(16.0)
            .align(Align::Start)
        },
    )
}
