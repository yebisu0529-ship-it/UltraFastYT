use gpui::{ClickEvent, Context, IntoElement, ParentElement, Styled, Window, div};
use gpui_component::{WindowExt as _, button::Button, notification::Notification};
use rytm_server::BackendError;

use crate::app::UltraFastApp;

struct UndoRemoval;

fn stale(app: &mut UltraFastApp) {
    app.store.toast(
        "info",
        app.store.t(
            "The queue has changed. No songs were moved.",
            "キューが変わったため、操作を取り消しました。",
        ),
    );
}

pub(super) fn remove(
    app: &mut UltraFastApp,
    index: usize,
    revision: u64,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let queue = &app.store.playback.queue;
    let Some(track) = queue
        .items
        .get(index)
        .filter(|_| queue.revision == revision)
    else {
        return stale(app);
    };
    let title = gpui::SharedString::from(track.title.clone());
    let job = app.store.spawn_backend(move |backend| async move {
        backend.remove_queue_item_at(index, Some(revision)).await
    });
    cx.spawn_in(window, async move |view, cx| {
        let outcome = job.await;
        let _ = cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                match outcome {
                    Ok(Ok(result)) => {
                        if revision.wrapping_add(1) == result.revision {
                            offer(app, title, result.revision, window, cx);
                        }
                    }
                    Ok(Err(BackendError::BadRequest(reason))) if reason == "queue_changed" => {
                        stale(app)
                    }
                    Ok(Err(err)) => app.store.toast("error", err.to_string()),
                    Err(err) => app.store.toast("error", err.to_string()),
                }
                cx.notify();
            })
        });
    })
    .detach();
}

fn offer(
    app: &UltraFastApp,
    title: gpui::SharedString,
    revision: u64,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let view = cx.entity().downgrade();
    let label = app.store.t("Undo", "元に戻す");
    let note = Notification::new()
        .id1::<UndoRemoval>("queue")
        .title(app.store.t("Removed from queue", "キューから外しました"))
        .content(move |_, _, _| {
            div()
                .text_sm()
                .truncate()
                .child(title.clone())
                .into_any_element()
        })
        .action(move |_, _, cx| {
            let view = view.clone();
            Button::new("queue-undo").label(label).on_click(cx.listener(
                move |note, _: &ClickEvent, window, cx| {
                    note.dismiss(window, cx);
                    let _ = view.update(cx, |app, cx| {
                        app.run_backend(
                            move |backend| async move {
                                match backend.undo_queue_removal(revision).await {
                                    Ok(_) => Ok(true),
                                    Err(BackendError::BadRequest(reason))
                                        if reason == "queue_changed" =>
                                    {
                                        Ok(false)
                                    }
                                    Err(err) => Err(err),
                                }
                            },
                            |app, restored, _| {
                                if restored {
                                    app.store.toast(
                                        "info",
                                        app.store.t("Returned to queue", "キューに戻しました"),
                                    );
                                } else {
                                    stale(app);
                                }
                            },
                            cx,
                        );
                    });
                },
            ))
        })
        .autohide(true);
    window.push_notification(note, cx);
}
