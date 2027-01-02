use gpui::{ClickEvent, Context, IntoElement, ParentElement, Styled, Window, div};
use gpui_component::{WindowExt as _, button::Button, notification::Notification};
use rytm_server::BackendError;

use super::queue_rows::QueuePlace;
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

pub(crate) fn remove(
    app: &mut UltraFastApp,
    place: QueuePlace,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let Some(track) = place.song(&app.store.playback.queue) else {
        return stale(app);
    };
    let title = gpui::SharedString::from(track.title.clone());
    let job = app
        .store
        .spawn_backend(move |backend| async move { place.remove(&*backend).await });
    cx.spawn_in(window, async move |view, cx| {
        let outcome = job.await;
        let _ = cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                match outcome {
                    Ok(Ok(result)) => {
                        if place.is_one_change_before(&result) {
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
