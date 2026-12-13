//! Beside-pane OKF entry viewer (`tessera show <id>`).
//!
//! Renders a focused TSP screen inside Tern with metadata, linked open tasks,
//! linked card count, backlinks, rendered Markdown, and one-click Edit in Tern /
//! Open source file; degrades cleanly to plain text outside Tern.

use std::path::PathBuf;
use std::time::Duration;

use tern_sdk::ui::{self, Node, Tone, View};
use tern_sdk::{Error as TernError, Event, Font, Input, Options, Session, SurfaceOptions, spans};

use crate::config::AppConfig;
use crate::daemon::{DaemonClient, DaemonRequest};
use crate::error::{Result, TesseraError};
use crate::index::EntryDetail;
use crate::ui::{muted, open_target_externally};

#[derive(Debug, Clone)]
enum ShowMsg {
    EditFile,
    OpenSource(String),
    CompleteTask(String),
    Refresh,
    Quit,
}

pub async fn run_show(
    cfg: &AppConfig,
    client: &DaemonClient,
    root_override: Option<&std::path::Path>,
    cache_override: Option<&std::path::Path>,
    area: &str,
    entry_id: &str,
) -> Result<()> {
    let detail = fetch_entry(client, root_override, cache_override, area, entry_id).await?;
    let Some(mut detail) = detail else {
        return Err(TesseraError::NotFound(format!("wiki entry \"{entry_id}\"")));
    };

    let Some(mut session) = Session::<ShowMsg>::connect(Options::new().app("tessera-show"))
        .map_err(|e| TesseraError::Validation(e.to_string()))?
    else {
        print!("{}", render_show(&detail, cfg, None).plain(100));
        return Ok(());
    };

    let sf = session
        .open(
            SurfaceOptions::screen()
                .title(detail.entry.title.clone())
                .font(Font::Sans)
                .closable(true),
        )
        .map_err(|e| TesseraError::Validation(e.to_string()))?;

    let mut notice: Option<String> = None;

    loop {
        if let Err(err) = session.render(sf, render_show(&detail, cfg, notice.as_deref())) {
            if is_closed(&err) {
                return Ok(());
            }
            return Err(TesseraError::Validation(err.to_string()));
        }

        let input =
            match tokio::task::block_in_place(|| session.next(Some(Duration::from_secs(30)))) {
                Ok(Some(inp)) => inp,
                Ok(None) => continue,
                Err(err) if is_closed(&err) => return Ok(()),
                Err(err) => return Err(TesseraError::Validation(err.to_string())),
            };

        let msg = match input {
            Input::Msg(m, _) => m,
            Input::Key(key) => {
                if key.is("ctrl+c")
                    || (!key.ctrl && !key.alt && matches!(key.name.as_str(), "q" | "escape"))
                {
                    ShowMsg::Quit
                } else if !key.ctrl && !key.alt && key.name == "e" {
                    ShowMsg::EditFile
                } else if !key.ctrl && !key.alt && key.name == "r" {
                    ShowMsg::Refresh
                } else {
                    continue;
                }
            }
            Input::Event(Event::Gone(_)) if !session.is_open(sf) => return Ok(()),
            Input::Event(_) | Input::Clipboard(_) => continue,
        };

        match msg {
            ShowMsg::Quit => {
                let _ = session.close();
                return Ok(());
            }
            ShowMsg::EditFile => {
                let abs = entry_abs_path(cfg, &detail);
                match open_target_externally(&abs.to_string_lossy()) {
                    Ok(()) => notice = Some(format!("Opened {} in Tern", detail.entry.rel_path)),
                    Err(e) => notice = Some(e),
                }
            }
            ShowMsg::OpenSource(target) => match open_target_externally(&target) {
                Ok(()) => notice = Some(format!("Opened {target}")),
                Err(e) => notice = Some(e),
            },
            ShowMsg::CompleteTask(task_id) => {
                match client
                    .request_or_start(
                        &DaemonRequest::TaskDone {
                            id: task_id,
                            on: None,
                            stop_clock: true,
                            actor: None,
                        },
                        root_override,
                        cache_override,
                        area,
                    )
                    .await
                {
                    Ok(_) => {
                        notice = Some("Task completed.".into());
                        if let Ok(Some(fresh)) =
                            fetch_entry(client, root_override, cache_override, area, entry_id).await
                        {
                            detail = fresh;
                        }
                    }
                    Err(e) => notice = Some(e.to_string()),
                }
            }
            ShowMsg::Refresh => {
                if let Ok(Some(fresh)) =
                    fetch_entry(client, root_override, cache_override, area, entry_id).await
                {
                    detail = fresh;
                    notice = Some("Refreshed.".into());
                }
            }
        }
    }
}

async fn fetch_entry(
    client: &DaemonClient,
    root_override: Option<&std::path::Path>,
    cache_override: Option<&std::path::Path>,
    area: &str,
    entry_id: &str,
) -> Result<Option<EntryDetail>> {
    let val = client
        .request_or_start(
            &DaemonRequest::WikiShow {
                id: entry_id.to_owned(),
            },
            root_override,
            cache_override,
            area,
        )
        .await?;
    Ok(serde_json::from_value(val)?)
}

fn entry_abs_path(cfg: &AppConfig, detail: &EntryDetail) -> PathBuf {
    cfg.area_root(&detail.entry.area)
        .unwrap_or_else(|_| cfg.wiki_root.clone())
        .join(&detail.entry.rel_path)
}

fn render_show(detail: &EntryDetail, _cfg: &AppConfig, notice: Option<&str>) -> View<ShowMsg> {
    let entry = &detail.entry;
    let status_tone = match entry.status.as_str() {
        "draft" => Tone::Warning,
        "deprecated" => Tone::Error,
        _ => Tone::Success,
    };

    let mut actions = ui::row().key("actions").gap("sm").child(
        ui::button("Edit in Tern")
            .key("edit")
            .variant("primary")
            .keys(["e"])
            .on_click(ShowMsg::EditFile),
    );

    if let Some(meta) = &entry.source_meta {
        if let Some(file) = &meta.file {
            actions = actions.child(
                ui::button("Open file")
                    .key("open_file")
                    .on_click(ShowMsg::OpenSource(file.clone())),
            );
        } else if let Some(url) = meta.resources.first() {
            actions = actions.child(
                ui::button("Open URL")
                    .key("open_url")
                    .on_click(ShowMsg::OpenSource(url.clone())),
            );
        }
    }

    actions = actions.child(
        ui::button("Close")
            .key("close")
            .variant("quiet")
            .on_click(ShowMsg::Quit),
    );

    let head = ui::row()
        .key("head")
        .justify("between")
        .align("center")
        .wrap(true)
        .gap("sm")
        .child(
            ui::row()
                .align("center")
                .gap("sm")
                .child(ui::text(ui::span(entry.title.clone()).style("title")))
                .child(ui::badge(entry.entry_type.clone()).tone(Tone::Neutral))
                .child(ui::badge(entry.status.clone()).tone(status_tone)),
        )
        .child(actions);

    let mut kv = ui::kv()
        .key("meta")
        .item("ID", entry.id.clone())
        .item("Trust", entry.tier.as_str());
    if let Some(stale) = &entry.stale_after {
        kv = kv.item("Revisit", format!("{stale} ({})", entry.staleness.as_str()));
    }
    if let Some(state) = entry.investigation_state {
        kv = kv.item("State", state.as_str());
    }
    if !entry.tags.is_empty() {
        kv = kv.item("Tags", entry.tags.join(", "));
    }
    if let Some(meta) = &entry.source_meta {
        if let Some(k) = &meta.kind {
            kv = kv.item("Source kind", k.clone());
        }
        if !meta.authors.is_empty() {
            kv = kv.item("Authors", meta.authors.join(", "));
        }
        if let Some(y) = &meta.year {
            kv = kv.item("Year", y.clone());
        }
        if let Some(f) = &meta.file {
            kv = kv.item("File", f.clone());
        }
    }
    if detail.linked_cards > 0 {
        kv = kv.item("Linked cards", detail.linked_cards.to_string());
    }
    if !detail.backlinks.is_empty() {
        let links = detail
            .backlinks
            .iter()
            .map(|b| b.title.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        kv = kv.item("Backlinks", links);
    }

    let mut children: Vec<Node<ShowMsg>> = vec![head.into()];
    if !entry.description.is_empty() {
        children.push(
            ui::text(muted(entry.description.clone()))
                .key("desc")
                .into(),
        );
    }
    children.push(ui::card().key("meta_card").child(kv).into());

    if !detail.open_tasks.is_empty() {
        let mut task_col = ui::col().gap("xs");
        for task in &detail.open_tasks {
            let plan = task
                .scheduled
                .as_deref()
                .or(task.deadline.as_deref())
                .unwrap_or("unplanned");
            task_col = task_col.child(
                ui::row()
                    .justify("between")
                    .align("center")
                    .gap("sm")
                    .child(ui::text(spans![
                        ui::span(task.title.clone()),
                        muted(format!("  {plan}"))
                    ]))
                    .child(
                        ui::button("Done")
                            .size(ui::ButtonSize::Sm)
                            .on_click(ShowMsg::CompleteTask(task.id.clone())),
                    ),
            );
        }
        children.push(
            ui::card()
                .key("tasks_card")
                .head(format!("Open tasks ({})", detail.open_tasks.len()))
                .child(task_col)
                .into(),
        );
    }

    if !entry.body.trim().is_empty() {
        children.push(ui::rule().key("body_rule").into());
        children.push(ui::md(entry.body.trim()).key("body").into());
    }

    let dock = ui::text(muted("e edit in Tern · r refresh · q close")).key("legend");
    let mut view = View::new()
        .main(ui::col().gap("md").children(children))
        .dock(dock);
    if let Some(msg) = notice {
        view = view.layer(ui::toast(msg).key("toast"));
    }
    view
}

fn is_closed(err: &TernError) -> bool {
    matches!(err, TernError::SurfaceClosed(_) | TernError::InputClosed)
}
