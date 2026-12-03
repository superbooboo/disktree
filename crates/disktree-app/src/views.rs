//! The screens: explore, review, running and done.
//!
//! Each function is a pure reading of [`Disktree`], so what a screen shows is
//! always exactly what the state says — there is no second copy of anything to
//! keep in sync.

use disktree_core::classify::Category;
use disktree_core::insights::{Candidate, Finding, STALE_DAYS};
use disktree_core::locale::tr;
use disktree_core::path_style::PathStyle;
use disktree_core::removal::{Plan, RemovalMode, Target};
use disktree_core::size::human_bytes;
use disktree_core::tr_format;
use disktree_core::tree::Metric;
use gpui_kit::base::CheckboxState;
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Div, DragMoveEvent, ElementId,
    Focusable as _, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseDownEvent, ParentElement, Rems, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, Window, anchored, deferred, div,
    pattern_slash, px, relative,
};
use gpui_omarchy::{
    ActiveTheme, ButtonVariant, ChoiceItem, Theme, alert_dialog, button,
    button_group, checkbox, dialog_button, dialog_description, dialog_popup,
    dialog_title, separator, with_tooltip,
};

use gpui_kit::prelude::FluentBuilder as _;

use crate::appearance;
use crate::palette;
use crate::state::{
    ColorMode, Crumb, Disktree, PANEL_REMS, Screen, panel_width,
};
use crate::treemap_view::{self, Mosaic};
use crate::ui::{icon, size, space, text};
use crate::widgets;

/// How many marks the review screen lists. Everything above the cap is still
/// removed; the list only stops being exhaustive, which it says out loud.
const LIST_LIMIT: usize = 1200;

/// The whole window.
pub fn root(
    app: &mut Disktree,
    window: &mut Window,
    cx: &mut Context<'_, Disktree>,
) -> Stateful<Div> {
    if app.volumes_open {
        app.prepare_picker_inputs(window, cx);
    }
    app.apply_focus(window, cx);
    let theme = cx.omarchy().clone();
    let body = match app.screen {
        Screen::Explore => explore(app, window, cx),
        Screen::Review => review(app, window, cx),
        Screen::Running => running(app, cx),
        Screen::Done => done(app, cx),
    };

    let mut root = div()
        .id("disktree-root")
        .debug_selector(|| "disktree-root".into())
        .track_focus(&app.focus)
        .key_context("Disktree")
        .on_action(cx.listener(|this, _: &crate::app_menu::Rescan, _, cx| {
            // Where `r` would: not behind the confirmation, and not under
            // the review list or a removal that is still running.
            if this.can_start_over() {
                this.refresh_scan(cx);
            }
        }))
        .on_action(cx.listener(
            |this, _: &crate::app_menu::OpenFolder, _, cx| {
                if this.can_start_over() {
                    this.open_folder(cx);
                }
            },
        ))
        .on_action(cx.listener(
            |this, _: &crate::app_menu::ShowInFinder, _, cx| {
                this.reveal_target(cx);
            },
        ))
        // Only where the history buttons are: the review screen has none.
        .on_action(cx.listener(|this, _: &crate::app_menu::GoBack, _, cx| {
            if this.screen == Screen::Explore {
                this.go_back(cx);
            }
        }))
        .on_action(cx.listener(
            |this, _: &crate::app_menu::GoForward, _, cx| {
                if this.screen == Screen::Explore {
                    this.go_forward(cx);
                }
            },
        ))
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if this.zoom_interface(event, window) {
                cx.notify();
                return;
            }
            if this.volumes_open {
                let editing = [&this.picker_host, &this.picker_path].into_iter()
                    .flatten().any(|input| input.read(cx).focus_handle(cx).is_focused(window));
                if editing && event.keystroke.key != "escape" { return; }
            }
            this.on_key_down(event, cx);
            this.apply_focus(window, cx);
        }))
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.background)
        .text_color(theme.foreground)
        .font_family(appearance::font(&theme))
        .text_size(text::BODY)
        .child(body);
    if let Some(tip) = cursor_tooltip(app, window, cx) {
        root = root.child(tip);
    }
    if app.show_help {
        root = root.child(help_overlay(app, cx));
    }
    if app.volumes_open {
        root = root.child(volumes_dialog(app, window, cx));
    }
    if app.confirm_open {
        root = root.child(delete_dialog(app, cx));
    }
    root
}

/// Discovery is lightweight; a separate, explicit action starts the walk.
fn volumes_dialog(
    app: &Disktree,
    window: &mut Window,
    cx: &mut Context<'_, Disktree>,
) -> impl IntoElement {
    let theme = cx.omarchy().clone();
    let entity = cx.entity().downgrade();
    let cancel = entity.clone();
    let source_ready = app.picker_source_matches(cx);
    let has_path = app.picker_has_path(cx);
    let can_scan = source_ready
        && !app.discovery.is_loading()
        && app.discovery.error().is_none()
        && (has_path || !app.volumes.is_empty());
    let show_locations = !app.picker_remote_tab
        || app.volumes_source.is_some()
        || !app.discovery.is_idle();

    let source_tabs = {
        let entity = entity.clone();
        button_group(
            "source-tabs",
            vec![
                ChoiceItem::new("source-local", tr("This computer", "本机")),
                ChoiceItem::new(
                    "source-remote",
                    tr("SSH remote", "SSH 远程主机"),
                ),
            ],
            Some(usize::from(app.picker_remote_tab)),
            move |index, window, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.set_picker_tab(index == 1, window, cx);
                });
            },
            window,
            cx,
        )
        .debug_selector(|| "source-tabs".into())
        .w_full()
        .p(space::XXS)
    };

    let host = app
        .picker_host
        .as_ref()
        .expect("picker prepared before rendering");
    let path = app
        .picker_path
        .as_ref()
        .expect("picker prepared before rendering");

    let mut rows = div()
        .id("volume-rows")
        .debug_selector(|| "volume-rows".into())
        .flex()
        .flex_col()
        .max_h(size::SOURCE_LIST_HEIGHT)
        .overflow_y_scroll()
        .bg(theme.inset)
        .border_1()
        .border_color(theme.divider());
    match &app.discovery.phase {
        crate::state::discovery_machine::Phase::Loading { .. } => {
            if let Some(url) = app.auth_url.clone() {
                rows = rows.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(space::SM)
                        .p(space::MD)
                        .child(dialog_description(
                            tr("Waiting for Tailscale SSH approval in your browser…", "正在等待你在浏览器中批准 Tailscale SSH 连接…"),
                            cx,
                        ))
                        .child(
                            div().flex().flex_row().child(
                                button(
                                    "source-auth-link",
                                    tr("Open login link", "打开登录链接"),
                                    ButtonVariant::Outline,
                                    cx,
                                )
                                .on_click(move |_, _, cx| {
                                    cx.open_url(&url);
                                }),
                            ),
                        ),
                );
            } else {
                rows =
                    rows.child(div().p(space::MD).child(dialog_description(
                        tr("Listing mounts…", "正在列出挂载点…"),
                        cx,
                    )));
            }
        }
        crate::state::discovery_machine::Phase::Installing { host } => {
            rows = rows.child(div().p(space::MD).child(dialog_description(
                tr_format!(
                    "Installing disktree-cli on {host}…",
                    "正在 {host} 上安装 disktree-cli…"
                ),
                cx,
            )));
        }
        crate::state::discovery_machine::Phase::Failed(error) => {
            if let Some(cmd) = disktree_core::remote::install_cli_command(error)
            {
                let host_name = app
                    .volumes_source
                    .clone()
                    .unwrap_or_else(|| tr("the server", "服务器").to_owned());
                let install_host = app.volumes_source.clone();
                let install_cmd = cmd.clone();
                let copy_cmd = cmd.clone();
                rows = rows.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(space::SM)
                        .p(space::MD)
                        .child(
                            div().text_color(theme.foreground).child(tr_format!(
                                "disktree-cli is not installed on {host_name}.", "{host_name} 尚未安装 disktree-cli。"
                            )),
                        )
                        .child(
                            div()
                                .p(space::SM)
                                .bg(theme.surface)
                                .border_1()
                                .border_color(theme.divider())
                                .font_family(theme.mono_font.clone())
                                .text_size(text::CAPTION)
                                .text_color(theme.secondary)
                                .child(cmd),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(space::SM)
                                .when_some(install_host, |row, host| {
                                    let label = tr_format!("Install on {host}", "安装到 {host}");
                                    let cmd = install_cmd.clone();
                                    row.child(
                                        button(
                                            "source-install-cli",
                                            label,
                                            ButtonVariant::Primary,
                                            cx,
                                        )
                                        .debug_selector(|| {
                                            "source-install-cli".into()
                                        })
                                        .on_click(cx.listener(
                                            move |this, _, _, cx| {
                                                this.install_remote_cli(
                                                    host.clone(),
                                                    cmd.clone(),
                                                    cx,
                                                );
                                            },
                                        )),
                                    )
                                })
                                .child(
                                    button(
                                        "source-copy-install",
                                        tr("Copy command", "复制命令"),
                                        ButtonVariant::Outline,
                                        cx,
                                    )
                                    .debug_selector(|| {
                                        "source-copy-install".into()
                                    })
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            cx.write_to_clipboard(
                                                gpui_kit::ClipboardItem::new_string(
                                                    copy_cmd.clone(),
                                                ),
                                            );
                                            this.picker_error = None;
                                            this.notice = Some((
                                                tr("Copied remote install command", "已复制远程安装命令")
                                                    .into(),
                                                gpui_omarchy::Status::Success,
                                            ));
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                );
            } else {
                rows = rows.child(
                    div()
                        .p(space::MD)
                        .text_color(theme.danger)
                        .child(error.clone()),
                );
            }
        }
        crate::state::discovery_machine::Phase::Idle
        | crate::state::discovery_machine::Phase::Ready
            if app.volumes.is_empty() =>
        {
            rows = rows.child(div().p(space::MD).child(dialog_description(
                tr(
                    "No mounts listed. Enter a folder path below.",
                    "没有可用的挂载点。请在下方输入文件夹路径。",
                ),
                cx,
            )));
        }
        crate::state::discovery_machine::Phase::Idle
        | crate::state::discovery_machine::Phase::Ready => {
            let count = app.volumes.len();
            for (index, volume) in app.volumes.iter().enumerate() {
                let highlighted = index == app.volume_highlight;
                let is_home = volume.device.as_deref()
                    == Some(tr("Home directory", "主目录"));
                let primary = if is_home {
                    tr("Home", "主目录").to_owned()
                } else {
                    volume.point.display().to_string()
                };
                let secondary = if is_home {
                    volume.point.display().to_string()
                } else {
                    volume.device.clone().unwrap_or_default()
                };
                let glyph = if is_home {
                    gpui_omarchy::IconName::FolderOpen
                } else {
                    gpui_omarchy::IconName::HardDrive
                };
                rows = rows.child(
                    div()
                        .id(ElementId::Name(format!("volume-{index}").into()))
                        .debug_selector(move || format!("volume-{index}"))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(space::SM)
                        .px(space::MD)
                        .py(space::SM)
                        .cursor_pointer()
                        .when(index + 1 < count, |row| {
                            row.border_b_1()
                                .border_color(theme.divider().opacity(0.45))
                        })
                        .when(highlighted, |row| {
                            row.bg(theme.accent.opacity(0.16))
                        })
                        .hover(|row| row.bg(theme.accent.opacity(0.1)))
                        .child(
                            gpui_omarchy::icon(glyph)
                                .size(icon::SM)
                                .text_color(if highlighted {
                                    theme.accent
                                } else {
                                    theme.secondary
                                })
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(text::BODY)
                                .font_weight(if highlighted {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if highlighted {
                                    theme.bright
                                } else {
                                    theme.foreground
                                })
                                .child(primary),
                        )
                        .when(!secondary.is_empty(), |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(text::CAPTION)
                                    .text_color(theme.secondary)
                                    .child(secondary),
                            )
                        })
                        .on_click(cx.listener(
                            move |this, event: &ClickEvent, window, cx| {
                                this.volume_highlight = index;
                                if event.click_count() >= 2 {
                                    this.choose_volume(cx);
                                    this.apply_focus(window, cx);
                                } else {
                                    window.focus(&this.confirm_focus, cx);
                                    cx.notify();
                                }
                            },
                        )),
                );
            }
        }
    }

    let mut popup = dialog_popup(cx)
        .w_full()
        .gap(space::MD)
        .child(dialog_title(tr("Open location", "打开位置"), cx))
        .child(source_tabs);

    if app.picker_remote_tab {
        let connect_variant = if source_ready {
            ButtonVariant::Outline
        } else {
            ButtonVariant::Primary
        };
        popup = popup.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(space::SM)
                .child(
                    gpui_omarchy::input("source-host", host, window, cx)
                        .debug_selector(|| "source-host".into())
                        .flex_1(),
                )
                .child(
                    button(
                        "source-connect",
                        tr("Connect", "连接"),
                        connect_variant,
                        cx,
                    )
                    .debug_selector(|| "source-connect".into())
                    .on_click(cx.listener(
                        |this, _, _, cx| {
                            this.connect_picker(cx);
                        },
                    )),
                ),
        );
        if !app.saved_ssh_hosts.is_empty() {
            let mut pills = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(space::XS);
            for (index, saved) in app.saved_ssh_hosts.iter().enumerate() {
                let active = app.volumes_source.as_deref()
                    == Some(saved.as_str())
                    && app.discovery.is_ready();
                let connect_host = saved.clone();
                let remove_host = saved.clone();
                pills = pills.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .bg(if active {
                            theme.accent.opacity(0.14)
                        } else {
                            theme.inset
                        })
                        .border_1()
                        .border_color(if active {
                            theme.accent
                        } else {
                            theme.control_border()
                        })
                        .child(
                            div()
                                .id(ElementId::Name(
                                    format!("saved-host-{index}").into(),
                                ))
                                .debug_selector(move || {
                                    format!("saved-host-{index}")
                                })
                                .px(space::SM)
                                .py(space::XXS)
                                .cursor_pointer()
                                .font_family(theme.mono_font.clone())
                                .text_size(text::CAPTION)
                                .text_color(if active {
                                    theme.bright
                                } else {
                                    theme.foreground
                                })
                                .hover(|row| row.bg(theme.accent.opacity(0.1)))
                                .child(saved.clone())
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.connect_saved_ssh_host(
                                            &connect_host,
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(
                                    format!("saved-host-remove-{index}").into(),
                                ))
                                .px(space::XS)
                                .py(space::XXS)
                                .cursor_pointer()
                                .text_color(theme.secondary)
                                .hover(|row| {
                                    row.text_color(theme.danger)
                                        .bg(theme.danger.opacity(0.1))
                                })
                                .child(
                                    gpui_omarchy::icon(
                                        gpui_omarchy::IconName::Close,
                                    )
                                    .size(icon::SM),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.remove_saved_ssh_host(
                                            &remove_host,
                                            cx,
                                        );
                                    },
                                )),
                        ),
                );
            }
            popup = popup.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::XS)
                    .child(widgets::eyebrow(
                        tr("Recent hosts", "最近连接的主机"),
                        cx,
                    ))
                    .child(pills),
            );
        }
    }

    if show_locations {
        let list_header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(widgets::eyebrow(
                if app.picker_remote_tab {
                    tr("Remote mounts", "远程挂载点")
                } else {
                    tr("Locations", "位置")
                },
                cx,
            ))
            .when_some(
                app.volumes_source.as_ref().filter(|_| {
                    app.picker_remote_tab && app.discovery.is_ready()
                }),
                |header, connected_host| {
                    header.child(
                        div()
                            .text_size(text::CAPTION)
                            .text_color(theme.secondary)
                            .child(tr_format!(
                                "{connected_host} · read-only",
                                "{connected_host} · 只读"
                            )),
                    )
                },
            );
        popup = popup.child(
            div()
                .flex()
                .flex_col()
                .gap(space::XS)
                .child(list_header)
                .child(rows),
        );
    } else {
        popup = popup.child(dialog_description(
            tr("Enter an SSH alias or user@host and connect to list its mounts. Remote scans are read-only.", "输入 SSH 别名或 user@host 并连接，即可查看挂载点。远程扫描为只读。"),
            cx,
        ));
    }

    if !app.picker_remote_tab || source_ready {
        popup = popup.child(
            div()
                .flex()
                .flex_col()
                .gap(space::XS)
                .child(widgets::eyebrow(tr("Folder path", "文件夹路径"), cx))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            gpui_omarchy::input(
                                "source-path",
                                path,
                                window,
                                cx,
                            )
                            .debug_selector(|| "source-path".into())
                            .flex_1(),
                        )
                        .when(!app.picker_remote_tab, |row| {
                            row.child(
                                button(
                                    "source-browse",
                                    tr("Browse…", "浏览…"),
                                    ButtonVariant::Outline,
                                    cx,
                                )
                                .debug_selector(|| "source-browse".into())
                                .on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.browse_local_folder(cx);
                                    }),
                                ),
                            )
                        }),
                ),
        );
    }

    popup = popup
        .children(app.picker_error.as_ref().map(|error| {
            div()
                .text_size(text::CAPTION)
                .text_color(theme.danger)
                .child(error.clone())
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(space::SM)
                .pt(space::XS)
                .child(
                    dialog_button(
                        "source-cancel",
                        tr("Cancel", "取消"),
                        ButtonVariant::Secondary,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _, window, cx| {
                            this.close_volumes(cx);
                            this.apply_focus(window, cx);
                        },
                    )),
                )
                .child(
                    dialog_button(
                        "source-scan",
                        tr("Scan", "扫描"),
                        ButtonVariant::Primary,
                        cx,
                    )
                    .disabled(!can_scan)
                    .on_click(cx.listener(
                        |this, _, window, cx| {
                            this.accept_picker(cx);
                            this.apply_focus(window, cx);
                        },
                    )),
                ),
        );

    let popup = div()
        .id("source-picker-scroll")
        .debug_selector(|| "source-picker".into())
        .w(size::SOURCE_PICKER)
        .max_w(Rems(
            window.viewport_size().width.as_f32() / app.rem
                * size::SOURCE_VIEWPORT_FRACTION,
        ))
        .max_h(Rems(
            window.viewport_size().height.as_f32() / app.rem
                * size::SOURCE_VIEWPORT_FRACTION,
        ))
        .overflow_y_scroll()
        .child(popup);
    let centred = centred_popup(popup, {
        let close = cancel.clone();
        move |_, window, cx| {
            let _ = close.update(cx, |this, cx| {
                this.close_volumes(cx);
                this.apply_focus(window, cx);
            });
        }
    });
    let accept = entity;
    alert_dialog(&app.confirm_focus, cx)
        .open(true)
        .on_ok(move |_, window, cx| {
            let _ = accept.update(cx, |this, cx| {
                let host_focused =
                    this.picker_host.as_ref().is_some_and(|input| {
                        input.read(cx).focus_handle(cx).is_focused(window)
                    });
                let path_focused =
                    this.picker_path.as_ref().is_some_and(|input| {
                        input.read(cx).focus_handle(cx).is_focused(window)
                    });
                if this.volumes_open {
                    if host_focused {
                        this.connect_picker(cx);
                    } else if path_focused {
                        this.choose_picker_path(cx);
                    } else {
                        this.accept_picker(cx);
                    }
                }
                this.apply_focus(window, cx);
            });
            false
        })
        .on_cancel(move |_, window, cx| {
            let _ = cancel.update(cx, |this, cx| {
                this.close_volumes(cx);
                this.apply_focus(window, cx);
            });
            false
        })
        .popup(centred)
}

/// Put a dialog's popup in the middle of the window, and close it when a
/// click lands outside it.
///
/// The base dialog hosts its popup as an ordinary child of a full-window box,
/// so a popup lands in the top-left corner unless something centres it. That
/// something ends up in front of the backdrop, which is what used to receive
/// the click that dismisses a dialog, so the click is taken here instead. The
/// card stops a mouse-down from reaching this wrapper, so a click on the
/// dialog itself stays the dialog's own.
fn centred_popup(
    card: impl IntoElement,
    on_outside: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id("dialog-outside")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        // Any button, as the backdrop took them: a right-click outside closes
        // the dialog too.
        .on_any_mouse_down(move |event, window, cx| {
            cx.stop_propagation();
            on_outside(event, window, cx);
        })
        .child(
            div()
                .id("dialog-card")
                .on_any_mouse_down(
                    |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                        cx.stop_propagation();
                    },
                )
                .child(card),
        )
}

/// A page over the dimmed window: the keys, for one. A press outside the
/// card closes it, as Escape does; one on the card is the card's own, and
/// nothing reaches the screen behind either way.
fn modal(
    id: &'static str,
    theme: &Theme,
    card: impl IntoElement,
    close: fn(&mut Disktree, &mut Context<'_, Disktree>),
    cx: &Context<'_, Disktree>,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.background.opacity(0.86))
        .on_any_mouse_down(cx.listener(
            move |this, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                close(this, cx);
                window.focus(&this.focus, cx);
            },
        ))
        .child(
            div()
                .id(ElementId::Name(format!("{id}-card").into()))
                .debug_selector(move || format!("{id}-card"))
                .on_any_mouse_down(
                    |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                        cx.stop_propagation();
                    },
                )
                .child(card),
        )
}

/// A page's heading with the way out of it at the far end, for a hand on
/// the mouse; Escape and a press outside do the same.
fn page_header(
    id: &'static str,
    glyph: gpui_omarchy::IconName,
    title: &'static str,
    close: fn(&mut Disktree, &mut Context<'_, Disktree>),
    cx: &Context<'_, Disktree>,
) -> Div {
    let theme = cx.omarchy();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::SM)
        .child(
            gpui_omarchy::icon(glyph)
                .size(icon::MD)
                .text_color(theme.accent),
        )
        .child(
            div()
                .text_size(text::TITLE)
                .font_weight(FontWeight::BOLD)
                .text_color(theme.bright)
                .child(title),
        )
        .child(div().flex_1())
        .child(
            button(id, tr("Close", "关闭"), ButtonVariant::Secondary, cx)
                .debug_selector(move || id.into())
                .tab_stop(false)
                .on_click(cx.listener(move |this, _, window, cx| {
                    close(this, cx);
                    window.focus(&this.focus, cx);
                })),
        )
}

/// The one question disktree asks: a permanent deletion cannot be undone, so
/// it is an alert dialog that names what goes and what comes back. The trash is
/// reversible and needs no dialog.
fn delete_dialog(
    app: &Disktree,
    cx: &mut Context<'_, Disktree>,
) -> impl IntoElement {
    let plan = app.plan();
    let title = match plan.targets.as_slice() {
        [only] => tr_format!(
            "Delete \u{201c}{}\u{201d} permanently?",
            "要永久删除“{}”吗？",
            short_name(&only.path, app.path_style())
        ),
        targets => tr_format!(
            "Delete {} items permanently?",
            "要永久删除 {} 项吗？",
            targets.len()
        ),
    };
    let body = tr_format!(
        "This frees {}. Deleted files can\u{2019}t be recovered; move them to the trash if you might need them again.",
        "预计释放 {}。永久删除后无法恢复。如需日后恢复，请移到回收站。",
        human_bytes(plan.bytes())
    );
    let confirm = cx.entity().downgrade();
    let cancel = confirm.clone();
    let actions = div()
        .flex()
        .flex_row()
        .justify_end()
        .gap(space::SM)
        .child(
            dialog_button(
                "delete-cancel",
                tr("Cancel", "取消"),
                ButtonVariant::Secondary,
                cx,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.cancel_delete(cx);
                this.apply_focus(window, cx);
            })),
        )
        .child(
            dialog_button(
                "delete-confirm",
                tr("Delete", "删除"),
                ButtonVariant::Danger,
                cx,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.confirm_delete(cx);
                this.apply_focus(window, cx);
            })),
        );
    let popup = dialog_popup(cx)
        .child(dialog_title(title, cx))
        .child(dialog_description(body, cx))
        .child(actions);
    // Built before the chain below, which moves `cancel` into its own
    // handler for Escape.
    let centred = centred_popup(popup, {
        let close = cancel.clone();
        move |_, window, cx| {
            let _ = close.update(cx, |this, cx| {
                this.cancel_delete(cx);
                this.apply_focus(window, cx);
            });
        }
    });
    alert_dialog(&app.confirm_focus, cx)
        .open(true)
        .on_ok(move |_, window, cx| {
            let _ = confirm.update(cx, |this, cx| {
                this.confirm_delete(cx);
                this.apply_focus(window, cx);
            });
            false
        })
        .on_cancel(move |_, window, cx| {
            let _ = cancel.update(cx, |this, cx| {
                this.cancel_delete(cx);
                this.apply_focus(window, cx);
            });
            false
        })
        .popup(centred)
}

// ── explore ─────────────────────────────────────────────────────────────

fn explore(
    app: &mut Disktree,
    window: &mut Window,
    cx: &mut Context<'_, Disktree>,
) -> Div {
    let theme = cx.omarchy().clone();
    if app.awaiting_root {
        return div()
            .debug_selector(|| "choose-root-idle".into())
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(space::LG)
            .p(space::XXL)
            .child(div().text_size(text::HEADING).child(tr(
                "Choose a source. Then choose a root.",
                "请选择要扫描的来源和位置。",
            )))
            .child(div().text_color(theme.secondary).child(tr(
                "Local or SSH · one mount at a time · no background scan",
                "本机或 SSH · 每次扫描一个挂载点 · 不在后台扫描",
            )))
            .child(
                button(
                    "choose-source",
                    tr("Choose source…", "选择来源…"),
                    ButtonVariant::Primary,
                    cx,
                )
                .on_click(cx.listener(
                    |this, _, window, cx| {
                        this.open_volumes(cx);
                        this.apply_focus(window, cx);
                    },
                )),
            );
    }
    let mosaic: Mosaic = app.prepare();
    app.tick_freshness_fades(window);
    let width_rems = window.viewport_size().width.as_f32() / app.rem;
    // The panel is where the selection, the marks and the disk live; it
    // only gives way when the mosaic would be too narrow to read.
    let panel = (app.show_selection || app.is_indexing())
        && width_rems >= PANEL_SHOWN_REMS;
    if panel && let Some(path) = selection_checkout(app) {
        app.ensure_git(&path, cx);
    }

    let viewport = if app.tree().is_none() {
        // The first walk of a home directory takes long enough that an
        // empty viewport would look broken; count the work instead.
        if app.scan_error.is_none()
            && let Some(preview) = &app.scan_preview
        {
            treemap_view::preview(preview, app, window, cx).into_any_element()
        } else {
            scanning_panel(app, &theme, cx).into_any_element()
        }
    } else {
        treemap_view::mosaic(mosaic, app, window, cx).into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(top_bar(app, &theme, window, cx))
        .child(
            div()
                .id("explore-body")
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                // The panel's handle starts the drag; the width follows the
                // pointer from here, wherever it goes in the window.
                .on_drag_move(cx.listener(
                    |this, event: &DragMoveEvent<PanelDrag>, window, cx| {
                        this.panel_rems = panel_width(
                            event.event.position.x.as_f32(),
                            window.viewport_size().width.as_f32(),
                            this.rem,
                        );
                        cx.notify();
                    },
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(trail_and_legend(app, &theme, cx))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_h_0()
                                .px(space::LG)
                                .pb(space::SM)
                                .child(viewport),
                        ),
                )
                .children(panel.then(|| side_panel(app, &theme, cx))),
        )
        .children((app.is_indexing() && !panel).then(|| {
            div()
                .px(space::LG)
                .py(space::SM)
                .child(indexing_compact(app, &theme, cx))
        }))
        .child(key_bar(app, &theme, cx))
}

/// The selection, when it is a checkout git can say something about.
fn selection_checkout(app: &Disktree) -> Option<std::path::PathBuf> {
    if app.remote.is_some() {
        return None;
    }
    let target = app.action_target()?;
    let node = app.node_at(&target)?;
    if !node.is_dir() {
        return None;
    }
    let path = app.path_at(&target)?;
    crate::git::is_checkout(&path).then_some(path)
}

/// Width, in rem, below which the side panel gives the mosaic its room.
const PANEL_SHOWN_REMS: f32 = 52.0;

/// What the panel handle drags. The width itself lives in the app state.
#[derive(Clone, Copy, Debug)]
struct PanelDrag;

/// A drag needs a view to draw under the pointer; resizing draws nothing.
struct NoGhost;

impl gpui_kit::Render for NoGhost {
    fn render(
        &mut self,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        div()
    }
}

// ── top bar ─────────────────────────────────────────────────────────────

/// The app, what the whole scan found, and the controls that decide what
/// is measured, on the edge they own.
fn top_bar(
    app: &Disktree,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<'_, Disktree>,
) -> Div {
    let source_button = {
        let (glyph, label, variant, icon_color) =
            if let Some(host) = &app.remote {
                (
                    gpui_omarchy::IconName::Globe,
                    Some(host.clone()),
                    ButtonVariant::Primary,
                    theme.accent,
                )
            } else {
                (
                    gpui_omarchy::IconName::FolderOpen,
                    None,
                    ButtonVariant::Outline,
                    theme.secondary,
                )
            };
        with_tooltip(
            button("choose-source", "", variant, cx)
                .debug_selector(|| "choose-source".into())
                .tab_stop(false)
                .flex_shrink_0()
                .px(space::XS)
                .py(space::XS)
                .gap(space::XS)
                .child(
                    gpui_omarchy::icon(glyph)
                        .size(icon::SM)
                        .text_color(icon_color),
                )
                .when_some(label, |btn, host| {
                    btn.child(
                        div().max_w(size::KEY_LANE).truncate().child(host),
                    )
                })
                .child(
                    gpui_omarchy::icon(gpui_omarchy::IconName::ChevronsUpDown)
                        .size(icon::SM)
                        .text_color(theme.secondary),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_volumes(cx);
                    this.apply_focus(window, cx);
                })),
            tr(
                "Open folder, disk or SSH remote · v",
                "打开文件夹、磁盘或 SSH 远程主机 · v",
            ),
        )
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::SM)
        .px(space::LG)
        .py(space::MD)
        .border_b_1()
        .border_color(theme.divider())
        .child(logo(theme))
        .child(source_button)
        // Where you are is navigation, and it belongs to the whole window.
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(trail(app, theme, cx)),
        )
        .child(view_settings(app, window, cx))
}

/// The trail, from `/`. Above the scanned root, a crumb widens the scan;
/// in the tree, it goes there, and its ▾ lists its siblings to jump to.
/// A deep trail keeps its first two steps and its last four.
fn trail(app: &Disktree, theme: &Theme, cx: &Context<'_, Disktree>) -> Div {
    let steps = app.breadcrumbs();
    let last = steps.len().saturating_sub(1);
    let widening_target = app.widening_target();
    let hidden = if steps.len() > TRAIL_STEPS {
        2..steps.len() - (TRAIL_STEPS - 3)
    } else {
        0..0
    };
    // Short of room, the trail gives up its start, never the crumb you are
    // in and its menu: content packed to the end overflows to the left.
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(space::XXS)
        .min_w_0()
        .overflow_hidden();
    for (index, (label, step)) in steps.into_iter().enumerate() {
        if hidden.contains(&index) {
            if index == hidden.start {
                row =
                    row.child(separator_glyph(theme, app.path_style())).child(
                        div()
                            .px(space::XS)
                            .text_color(theme.secondary.opacity(0.6))
                            .child("…"),
                    );
            }
            continue;
        }
        // The root is its own separator: "/" then "home", not "/ / home".
        if index > 1 {
            row = row.child(separator_glyph(theme, app.path_style()));
        }
        let id = ElementId::Name(SharedString::from(format!("crumb-{index}")));
        let crumb = match step {
            Crumb::Above(path) => {
                let pending = widening_target == Some(path.as_path());
                with_tooltip(
                    widgets::crumb(id, label, false, cx)
                        .text_color(if pending {
                            palette::highlight(theme)
                        } else {
                            theme.secondary.opacity(0.7)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.widen_to(path.clone(), cx);
                        })),
                    tr(
                        "Scan from here · what is below is reused",
                        "从此处扫描 · 复用已扫描的内容",
                    ),
                )
                .into_any_element()
            }
            Crumb::Tree(path) => {
                tree_crumb(app, theme, id, label, path, index == last, cx)
            }
        };
        row = row.child(crumb);
    }
    row
}

/// Steps a trail shows before it folds its middle into an ellipsis.
const TRAIL_STEPS: usize = 7;

/// The scanned machine's path separator, so the trail reads like the paths
/// shown elsewhere: `/` here and on SSH hosts, `\` on Windows.
fn separator_glyph(theme: &Theme, style: PathStyle) -> Div {
    div()
        .text_color(theme.secondary.opacity(0.5))
        .text_size(text::BODY)
        .child(style.separator().to_string())
}

/// A crumb in the tree. Its label goes there (the current one opens the
/// menu instead, being there already); its ▾ opens the sibling menu.
fn tree_crumb(
    app: &Disktree,
    theme: &Theme,
    id: ElementId,
    label: String,
    path: Vec<usize>,
    current: bool,
    cx: &Context<'_, Disktree>,
) -> gpui_kit::AnyElement {
    let Some((&index, parent)) = path.split_last() else {
        // The scanned root: no siblings in the tree to offer.
        return widgets::crumb(id, label, current, cx)
            .on_click(
                cx.listener(move |this, _, _, cx| this.go_to(Vec::new(), cx)),
            )
            .into_any_element();
    };
    let parent = parent.to_vec();
    let open = app
        .crumb_menu
        .as_ref()
        .is_some_and(|menu| menu.parent == parent && menu.current == index);
    let chevron_path = path.clone();
    let label_path = path;
    let chip = div()
        .flex()
        .flex_row()
        .items_center()
        .when(current || open, |this| this.bg(theme.hover_fill()))
        .child(widgets::crumb(id.clone(), label, current, cx).on_click(
            cx.listener(move |this, _, _, cx| {
                if current {
                    this.open_crumb_menu(&label_path, cx);
                } else {
                    this.go_to(label_path.clone(), cx);
                }
            }),
        ))
        .child(
            div()
                .id(ElementId::Name(format!("{id}-menu").into()))
                .debug_selector({
                    let name = format!("{id}-menu");
                    move || name
                })
                .px(space::XS)
                .py(space::XXS)
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .hover(|style| {
                    style.bg(theme.hover_fill()).text_color(theme.bright)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.crumb_menu.is_some() {
                        this.crumb_menu = None;
                        cx.notify();
                    } else {
                        this.open_crumb_menu(&chevron_path, cx);
                    }
                }))
                .child("▾"),
        );
    div()
        .flex()
        .flex_col()
        .child(chip)
        .when(open, |this| {
            this.child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(px(8.))
                        .offset(gpui_kit::point(px(0.), px(4.)))
                        .child(sibling_menu(app, theme, &parent, cx)),
                )
                .with_priority(2),
            )
        })
        .into_any_element()
}

/// The siblings of a crumb, largest first, with a share bar in each one's
/// colour and its size: a sideways jump without going up first.
fn sibling_menu(
    app: &Disktree,
    theme: &Theme,
    parent: &[usize],
    cx: &Context<'_, Disktree>,
) -> impl IntoElement {
    let (rows, more) = app.siblings(parent);
    let menu = app.crumb_menu.clone();
    let largest = rows.first().map_or(1, |row| row.value.max(1));
    let parent_name = app.node_at(parent).map_or_else(String::new, |node| {
        if parent.is_empty() {
            app.display_path(&app.root_path)
        } else {
            node.name.to_string()
        }
    });
    let metric = app.options.metric;
    let mut panel = div()
        .id("sibling-menu")
        .debug_selector(|| "sibling-menu".into())
        .occlude()
        .flex()
        .flex_col()
        .w(size::SIBLING_MENU)
        .max_h(size::SIBLING_MENU_HEIGHT)
        .overflow_y_scroll()
        .p(space::XS)
        .bg(theme.surface)
        .border_1()
        .border_color(theme.control_border())
        .shadow_lg()
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.crumb_menu = None;
            cx.notify();
        }))
        .child(
            div()
                .px(space::SM)
                .py(space::XS)
                .text_size(text::CAPTION)
                .text_color(theme.secondary.opacity(0.8))
                .child(tr_format!(
                    "Siblings in {parent_name}",
                    "{parent_name} 中的同级项目"
                )),
        );
    for (row_index, row) in rows.into_iter().enumerate() {
        let current =
            menu.as_ref().is_some_and(|menu| menu.current == row.index);
        let highlighted = menu
            .as_ref()
            .is_some_and(|menu| menu.highlighted == row_index);
        let parent = parent.to_vec();
        let accent = palette::category_accent(theme, row.category);
        let value = match metric {
            Metric::Bytes => human_bytes(row.value),
            Metric::Files => widgets::human_count(row.value),
        };
        panel = panel.child(
            div()
                .id(ElementId::Name(format!("sibling-{row_index}").into()))
                .flex()
                .flex_row()
                .items_center()
                .gap(space::MD)
                .px(space::SM)
                .py(space::XS)
                .when(highlighted, |this| this.bg(theme.hover_fill()))
                .hover(|style| style.bg(theme.hover_fill()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_sibling(&parent, row.index, cx);
                    window.focus(&this.focus, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(text::BODY)
                        .text_color(if row.is_dir {
                            theme.bright
                        } else {
                            theme.foreground
                        })
                        .when(current, |this| {
                            this.font_weight(FontWeight::BOLD)
                        })
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(row.name),
                )
                .child(div().flex_shrink_0().w(size::ROW_BAR).child(
                    widgets::bar(row.value as f32 / largest as f32, accent, cx),
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(size::SIZE_LANE)
                        .flex()
                        .justify_end()
                        .text_size(text::BODY)
                        .text_color(theme.secondary)
                        .child(value),
                ),
        );
    }
    if more > 0 {
        panel = panel.child(
            div()
                .px(space::SM)
                .py(space::XS)
                .text_size(text::CAPTION)
                .text_color(theme.secondary.opacity(0.7))
                .child(tr_format!("+{more} smaller", "另有 {more} 个较小项目")),
        );
    }
    panel
}

/// Four tiles in category colours, and the name.
fn logo(theme: &Theme) -> Div {
    let tile = |category| {
        div()
            .size(space::SM)
            .bg(palette::category_accent(theme, category))
    };
    let column = |top, bottom| {
        div()
            .flex()
            .flex_col()
            .gap(space::XXS)
            .child(tile(top))
            .child(tile(bottom))
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::SM)
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .gap(space::XXS)
                .child(column(Category::Code, Category::Synced))
                .child(column(Category::AgentScratch, Category::Toolchain)),
        )
        .child(
            div()
                .text_size(text::HEADING)
                .font_weight(FontWeight::BOLD)
                .text_color(theme.bright)
                .child("disktree"),
        )
}

/// How the mosaic is measured and drawn, as real controls with visible state.
///
/// Every control hands the keyboard straight back to the treemap: arrows,
/// Space and Enter belong to the tiles, and a settings click must not quietly
/// capture them.
fn view_settings(
    app: &Disktree,
    window: &mut Window,
    cx: &mut Context<'_, Disktree>,
) -> Div {
    let focus = app.focus.clone();
    let entity = cx.entity().downgrade();

    let mode = {
        let entity = entity.clone();
        let focus = focus.clone();
        button_group(
            "mode",
            vec![
                ChoiceItem::new("size", tr("Size", "大小")),
                ChoiceItem::new("files", tr("Files", "文件数")),
                ChoiceItem::new("age", tr("Age", "修改时间")),
            ],
            Some(app.mode_index()),
            move |index, window, cx| {
                let _ = entity.update(cx, |this, cx| this.set_mode(index, cx));
                window.focus(&focus, cx);
            },
            window,
            cx,
        )
        .w(size::RANKING_CHOICE)
        // Tighter than a standalone group, so the segmented control shares
        // the checkboxes' height and centre line.
        .p(space::XXS)
    };

    let check = |on: bool| {
        if on {
            CheckboxState::Checked
        } else {
            CheckboxState::Unchecked
        }
    };
    let hidden = {
        checkbox(
            "hidden",
            tr("Hidden files", "隐藏文件"),
            check(app.options.include_hidden),
            cx,
        )
        .tab_stop(false)
        .on_change(move |_, _, window, cx| {
            let _ = entity.update(cx, |this, cx| {
                this.toggle_hidden(cx);
            });
            window.focus(&focus, cx);
        })
    };

    let theme = cx.omarchy().clone();
    // Back and forward through the directories visited, beside the choices
    // that change how the one on screen is drawn.
    let travel = |id: &'static str,
                  label: &'static str,
                  enabled: bool,
                  back: bool,
                  go: fn(&mut Disktree, &mut Context<'_, Disktree>),
                  cx: &mut Context<'_, Disktree>| {
        let shown = app.history_hover == Some(back);
        div()
            .id(ElementId::Name(format!("{id}-hover").into()))
            .debug_selector(move || id.into())
            .relative()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                // Leaving one button can be reported after entering the
                // other; only the button that owns the card takes it away.
                if *hovered {
                    this.history_hover = Some(back);
                } else if this.history_hover == Some(back) {
                    this.history_hover = None;
                }
                cx.notify();
            }))
            .child(
                button(id, label, ButtonVariant::Secondary, cx)
                    .tab_stop(false)
                    .disabled(!enabled)
                    // Borderless: glyphs on the bar, not controls in a
                    // frame. Hover keeps the fill but not the outline it
                    // would add.
                    .hover(|style| {
                        style
                            .bg(theme.hover_fill())
                            .border_color(theme.foreground.opacity(0.))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        go(this, cx);
                        window.focus(&this.focus, cx);
                    })),
            )
            .when(shown, |this| {
                // Anchored to a holder pinned at the button's bottom edge, so
                // the card hangs below it and never covers it; deferred so it
                // paints over the mosaic.
                this.child(
                    div().absolute().top_full().left_0().child(
                        deferred(
                            anchored()
                                .snap_to_window_with_margin(px(8.))
                                .offset(gpui_kit::point(px(0.), px(4.)))
                                .child(history_card(app, back, cx)),
                        )
                        .with_priority(2),
                    ),
                )
            })
    };
    let history = div()
        .flex()
        .flex_row()
        .items_center()
        .child(travel(
            "history-back",
            "<",
            app.can_go_back(),
            true,
            Disktree::go_back,
            cx,
        ))
        .child(travel(
            "history-forward",
            ">",
            app.can_go_forward(),
            false,
            Disktree::go_forward,
            cx,
        ));

    let depth = app.layout_options.max_depth;
    let stepper = |id: &'static str,
                   label: &'static str,
                   step: i32,
                   cx: &mut Context<'_, Disktree>| {
        button(id, label, ButtonVariant::Secondary, cx)
            .tab_stop(false)
            .disabled(if step < 0 { depth <= 1 } else { depth >= 6 })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.adjust_depth(step, cx);
                window.focus(&this.focus, cx);
            }))
    };
    let depth_control = with_tooltip(
        div()
            .id("depth")
            .flex()
            .flex_row()
            .items_center()
            .border_1()
            .border_color(theme.control_border())
            .child(
                div()
                    .px(space::SM)
                    .text_size(text::BODY)
                    .text_color(theme.foreground)
                    .child(tr_format!("Depth {depth}", "深度 {depth}")),
            )
            .child(stepper("depth-less", "\u{2212}", -1, cx))
            .child(stepper("depth-more", "+", 1, cx)),
        tr(
            "Levels drawn at once \u{00b7} [ and ]",
            "同时显示的目录层数 · [ 和 ]",
        ),
    );

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::SM)
        .flex_shrink_0()
        .child(history)
        .child(mode)
        .child(hidden)
        .child(depth_control)
}

// ── trail and legend ────────────────────────────────────────────────────

/// Where you are, as a clickable trail, and what the colours mean, on one
/// row over the mosaic.
fn trail_and_legend(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::LG)
        .px(space::LG)
        .py(space::SM)
        .child(scan_totals(app, theme));
    if app.find.is_visible() {
        row = row.child(find_field(app, theme));
    }
    row.child(div().flex_1()).child(legend(app, theme, cx))
}

/// What the whole scan found, as one quiet line; unreadable paths are
/// flagged in the warning colour when there are any.
fn scan_totals(app: &Disktree, theme: &Theme) -> Div {
    if app.is_indexing() {
        return div()
            .text_size(text::CAPTION)
            .text_color(theme.secondary)
            .child(if app.is_refreshing() {
                tr(
                    "Refreshing · showing the previous scan",
                    "正在刷新 · 显示上次扫描结果",
                )
            } else {
                tr(
                    "Live overview · incomplete · top-level contributions",
                    "实时预览 · 扫描尚未完成 · 顶层目录占用",
                )
            });
    }
    let tree = app.tree();
    let bytes = tree.map_or(app.progress.bytes, |node| node.bytes);
    let files = tree.map_or(app.progress.files, |node| node.files);
    let dirs = tree.map_or(app.progress.dirs, |node| u64::from(node.dirs));
    let errors = app.progress.errors;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::SM)
        .flex_shrink_0()
        .text_size(text::CAPTION)
        .text_color(theme.secondary)
        .child(div().text_color(theme.foreground).child(human_bytes(bytes)))
        .child(tr_format!(
            "· {} files · {} dirs",
            "· {} 个文件 · {} 个目录",
            widgets::human_count(files),
            widgets::human_count(dirs)
        ))
        .when(errors > 0, |this| {
            this.child(div().text_color(theme.warning).child(tr_format!(
                "· {} unreadable",
                "· {} 项无法读取",
                widgets::human_count(errors)
            )))
        })
        .when(
            matches!(
                app.freshness,
                Some(disktree_scanner::Freshness::Fresh { .. })
            ),
            |this| this.child(tr("· cached", "· 来自缓存")),
        )
}

/// The key to the colours: the categories, or the age ramp in age mode.
/// Clipped from the trailing end when the row runs out of room.
fn legend(app: &Disktree, theme: &Theme, cx: &App) -> Div {
    let item = |swatch: Div, label: &'static str| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::XS)
            .flex_shrink_0()
            .child(swatch)
            .child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(theme.secondary)
                    .child(label),
            )
    };
    let mut lane = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::MD)
        .min_w_0()
        .overflow_hidden();
    if app.color_mode == ColorMode::Age {
        for (bucket, (_, english, chinese)) in
            palette::AGE_BUCKETS.iter().enumerate()
        {
            lane = lane.child(item(
                widgets::swatch(palette::age_accent(theme, bucket)),
                tr(english, chinese),
            ));
        }
    } else {
        for category in Category::LEGEND {
            lane = lane.child(item(
                widgets::swatch(palette::category_accent(theme, category)),
                category.label(),
            ));
        }
    }
    let ground = palette::category_fill(theme, Category::Other, 0);
    let hatch = cx.omarchy().bright.opacity(0.5);
    let show_queued = app.is_refreshing();
    let show_stale = matches!(
        app.freshness,
        Some(disktree_scanner::Freshness::Stale { .. })
    );
    let stale_swatch = div()
        .flex_shrink_0()
        .size(size::SWATCH)
        .bg(palette::mix(ground, theme.inset, 0.28));
    let queued_swatch = div()
        .flex_shrink_0()
        .size(size::SWATCH)
        .bg(palette::mix(ground, theme.inset, 0.42))
        .border_1()
        .border_color(theme.control_border());
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::MD)
        .min_w_0()
        .overflow_hidden()
        .child(item(
            widgets::hatch_swatch(hatch, ground),
            tr("Reclaimable", "可回收"),
        ))
        .when(show_stale, |row| {
            row.child(item(stale_swatch, tr("Stale", "待更新")))
        })
        .when(show_queued, |row| {
            row.child(item(queued_swatch, tr("Queued", "排队中")))
        })
        .child(lane)
}

// ── side panel ──────────────────────────────────────────────────────────

/// Selection, worth a look, marked, and the disk: everything a decision
/// needs, next to the mosaic rather than under it.
fn side_panel(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    let rule = || div().h(px(1.)).bg(theme.divider());
    // A hairline to look at, a wider strip to grab; double-click resets.
    let handle = div()
        .id("panel-handle")
        .debug_selector(|| "panel-handle".into())
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(-3.))
        .w(px(6.))
        .cursor_col_resize()
        .hover(|style| style.bg(theme.accent.opacity(0.35)))
        .on_drag(PanelDrag, |_, _, _, cx| cx.new(|_| NoGhost))
        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
            if event.click_count() >= 2 {
                this.panel_rems = PANEL_REMS;
                cx.notify();
            }
        }));
    div()
        .relative()
        .flex()
        .flex_col()
        .gap(space::LG)
        .w(Rems(app.panel_rems))
        .flex_shrink_0()
        .min_h_0()
        .px(space::LG)
        .py(space::LG)
        .border_l_1()
        .border_color(theme.divider())
        .bg(theme.surface)
        .child(handle)
        .child(if app.tree().is_none() && app.is_indexing() {
            indexing_progress(app, theme, cx)
        } else {
            selection_section(app, theme, cx)
        })
        .child(rule())
        // The lists scroll; the selection above and the disk below stay put,
        // so the two numbers that matter never leave the screen.
        .child(
            div()
                .id("panel-lists")
                .flex()
                .flex_col()
                .gap(space::LG)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(worth_section(app, theme, cx))
                .child(rule())
                .child(marked_section(app, theme, cx)),
        )
        .when(app.tree().is_some() && app.is_indexing(), |panel| {
            panel.child(indexing_progress(app, theme, cx))
        })
        .children(notice_line(app, theme, cx))
        .children(privacy_line(app, theme, cx))
        .children(administrator_line(app, theme, cx))
        .child(disk_section(app, theme, cx))
}

/// What the keys act on: compact, static-height summary with Open, Mark and
/// Refresh icon controls in the top right so the lists below never jump.
fn selection_section(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    let target = app.action_target().unwrap_or_else(|| app.crumbs.clone());
    let node = app.node_at(&target);
    let path = app.path_at(&target);
    let marked = path.as_deref().is_some_and(|path| app.marks.contains(path));
    let covered_by = marks_ancestor(app, path.as_deref());
    let is_current_root = target == app.crumbs;
    let can_open = node.is_some_and(|n| n.is_dir() && !is_current_root);
    let can_mark = node.is_some() && !is_current_root;
    let highlight = palette::highlight(theme);

    let open_crumbs = target.clone();
    let open_btn = with_tooltip(
        button("open", "", ButtonVariant::Outline, cx)
            .accessibility_label(tr("Open directory", "打开目录"))
            .debug_selector(|| "selection-open".into())
            .tab_stop(false)
            .px(space::XS)
            .py(space::XS)
            .disabled(!can_open)
            .child(
                gpui_omarchy::icon(gpui_omarchy::IconName::FolderOpen)
                    .size(icon::SM)
                    .text_color(if can_open {
                        theme.foreground
                    } else {
                        theme.secondary
                    }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.go_to(open_crumbs.clone(), cx);
                window.focus(&this.focus, cx);
            })),
        tr("Open directory · Enter", "打开目录 · Enter"),
    );

    let ancestor = path.as_deref().and_then(|path| app.marked_ancestor(path));
    let mark_crumbs = target.clone();
    let unmark_mode = marked || covered_by.is_some();
    let mark_tip = match &ancestor {
        Some(ancestor) if !marked => {
            tr_format!(
                "Unmark {} · Space",
                "取消标记 {} · 空格",
                short_name(ancestor, app.path_style())
            )
        }
        _ if marked => tr("Unmark · Space", "取消标记 · 空格").to_owned(),
        _ => tr("Mark for removal · Space", "标记待清理 · 空格").to_owned(),
    };
    let mark_glyph = if unmark_mode {
        gpui_omarchy::IconName::Close
    } else {
        gpui_omarchy::IconName::Delete
    };
    let mark_icon_color = if !can_mark {
        theme.secondary
    } else if unmark_mode {
        theme.danger
    } else {
        theme.foreground
    };
    let mark_btn_inner = button(
        "mark",
        "",
        if unmark_mode && can_mark {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Outline
        },
        cx,
    )
    .accessibility_label(mark_tip.clone())
    .debug_selector(|| "selection-mark".into())
    .tab_stop(false)
    .px(space::XS)
    .py(space::XS)
    .disabled(!can_mark)
    .child(
        gpui_omarchy::icon(mark_glyph)
            .size(icon::SM)
            .text_color(mark_icon_color),
    )
    .on_click(cx.listener(move |this, _, window, cx| {
        if let Some(ancestor) = ancestor.as_deref().filter(|_| !marked) {
            this.unmark(ancestor, cx);
        } else {
            this.toggle_mark(&mark_crumbs.clone(), cx);
        }
        window.focus(&this.focus, cx);
    }));
    let mark_btn_inner = if unmark_mode && can_mark {
        mark_btn_inner.border_color(theme.danger)
    } else {
        mark_btn_inner
    };
    let mark_btn = with_tooltip(mark_btn_inner, mark_tip);

    let refresh_btn = with_tooltip(
        button("refresh-scan", "", ButtonVariant::Outline, cx)
            .accessibility_label(tr("Refresh scan", "重新扫描"))
            .debug_selector(|| "refresh-scan".into())
            .tab_stop(false)
            .px(space::XS)
            .py(space::XS)
            .disabled(app.is_indexing())
            .child(
                gpui_omarchy::icon(gpui_omarchy::IconName::RotateCw)
                    .size(icon::SM)
                    .text_color(theme.foreground),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.refresh_scan(cx);
                window.focus(&this.focus, cx);
            })),
        tr("Refresh scan · r", "重新扫描 · r"),
    );

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(space::SM)
        .child(widgets::eyebrow(tr("Selection", "当前选中"), cx))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(space::XS)
                .child(refresh_btn)
                .child(open_btn)
                .child(mark_btn),
        );

    let section = div()
        .debug_selector(|| "selection-section".into())
        .flex()
        .flex_col()
        .gap(space::SM)
        .h(size::SELECTION_HEIGHT)
        .flex_shrink_0()
        .overflow_hidden()
        .child(header);

    let Some(node) = node else {
        return section.child(div().text_color(theme.secondary).child(tr(
            "Point at a tile or select one with the arrows",
            "将鼠标指向一个方块，或按方向键选择",
        )));
    };
    let root_value = app.tree().map_or(0, |tree| tree.bytes);

    let identity =
        div()
            .flex()
            .flex_col()
            .gap(space::XXS)
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::SM)
                    .min_w_0()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(space::XS)
                            .h(text::HEADING)
                            .bg(palette::category_accent(theme, node.category)),
                    )
                    .child(
                        div()
                            .text_size(text::HEADING)
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.bright)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(node.name.to_string()),
                    ),
            )
            .child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(theme.secondary)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(path.as_deref().map_or_else(String::new, |path| {
                        app.display_path(path)
                    })),
            );

    let mut chips = Vec::new();
    match app.tile_freshness(&target) {
        treemap_view::TileFreshness::Fresh => {}
        treemap_view::TileFreshness::Stale => {
            chips.push(widgets::chip(
                tr("Stale", "待更新"),
                theme.secondary,
                cx,
            ));
        }
        treemap_view::TileFreshness::Scheduled => {
            chips.push(widgets::chip(
                tr("Queued", "排队中"),
                theme.secondary,
                cx,
            ));
        }
        treemap_view::TileFreshness::Updating => {
            chips.push(widgets::chip(
                tr("Refreshing…", "正在刷新…"),
                theme.foreground,
                cx,
            ));
        }
    }
    if marked {
        chips.push(widgets::chip(tr("Marked", "已标记"), theme.danger, cx));
    } else if let Some(ancestor) = &covered_by {
        chips.push(widgets::chip(
            tr_format!("Goes with {ancestor}", "随 {ancestor} 一起清理"),
            theme.danger,
            cx,
        ));
    }
    if node.read_error {
        chips.push(widgets::chip(
            tr("Partly unreadable", "部分内容无法读取"),
            theme.warning,
            cx,
        ));
    }

    let (number, unit) = match app.options.metric {
        Metric::Bytes => widgets::split_size(&human_bytes(node.bytes)),
        Metric::Files => (
            widgets::human_count(node.files),
            tr("files", "个文件").into(),
        ),
    };
    let share = node.bytes as f32 / root_value.max(1) as f32;
    let measure = div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .child(
            div()
                .flex()
                .flex_row()
                .items_end()
                .justify_between()
                .gap(space::SM)
                .child(widgets::measure(
                    number,
                    text::FIGURE,
                    unit,
                    text::BODY,
                    cx,
                ))
                .when(!chips.is_empty(), |row| {
                    row.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(space::XS)
                            .overflow_hidden()
                            .children(chips),
                    )
                }),
        )
        .child(widgets::bar(share, highlight, cx));

    let fourth = if app.remote.is_none()
        && node.is_dir()
        && let Some(path) = &path
        && crate::git::is_checkout(path)
    {
        let value = match app.git.get(path) {
            Some(Some(state)) => state.summary(),
            Some(None) => tr("not readable", "无法读取").to_string(),
            None => tr("asking\u{2026}", "正在读取…").to_string(),
        };
        let clean =
            matches!(app.git.get(path), Some(Some(state)) if state.is_clean());
        widgets::figure(
            "Git",
            value,
            if clean { theme.success } else { theme.bright },
            cx,
        )
    } else {
        let kind = node.reclaim.map_or_else(
            || node.category.label().to_string(),
            |reason| {
                format!("{} \u{00b7} {}", node.category.label(), reason.label())
            },
        );
        widgets::figure(tr("Kind", "类型"), kind, theme.bright, cx)
    };
    let grid = div()
        .flex()
        .flex_col()
        .gap(space::SM)
        .child(
            div()
                .flex()
                .flex_row()
                .gap(space::SM)
                .child(div().flex_1().min_w_0().child(widgets::figure(
                    tr("Of scan", "占扫描总量"),
                    widgets::percent(node.bytes, root_value),
                    theme.bright,
                    cx,
                )))
                .child(div().flex_1().min_w_0().child(widgets::figure(
                    tr("Files", "文件数"),
                    widgets::human_count(node.files),
                    theme.bright,
                    cx,
                ))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(space::SM)
                .child(div().flex_1().min_w_0().child(widgets::figure(
                    tr("Last write", "最后修改"),
                    widgets::ago(crate::state::now_seconds(), node.modified),
                    theme.bright,
                    cx,
                )))
                .child(div().flex_1().min_w_0().child(fourth)),
        );

    section.child(identity).child(measure).child(grid)
}

/// The biggest things that could plausibly go, with their total.
fn worth_section(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    let total: u64 = app.insights.iter().map(|candidate| candidate.bytes).sum();
    let largest = app.insights.first().map_or(1, |candidate| candidate.bytes);
    let highlight = palette::highlight(theme);
    let mut section = div().flex().flex_col().gap(space::XS).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .pb(space::XS)
            .child(widgets::eyebrow(tr("Worth a look", "清理建议"), cx))
            .when(total > 0, |this| {
                this.child(
                    div()
                        .text_size(text::CAPTION)
                        .text_color(highlight)
                        .child(human_bytes(total)),
                )
            }),
    );
    if app.insights.is_empty() {
        return section.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(if app.tree().is_some() {
                    tr(
                        "Nothing obviously disposable",
                        "暂未发现明显可清理的项目",
                    )
                } else {
                    tr("Waiting for the scan", "等待扫描结果")
                }),
        );
    }
    let selected = app.action_target();
    for (index, candidate) in app.insights.iter().enumerate() {
        let Some(node) = app.node_at(&candidate.crumbs) else {
            continue;
        };
        let (title, detail) = insight_text(app, candidate);
        let accent = palette::category_accent(theme, node.category);
        let active = selected.as_deref() == Some(candidate.crumbs.as_slice());
        let crumbs = candidate.crumbs.clone();
        section = section.child(
            div()
                .id(ElementId::Name(format!("insight-{index}").into()))
                .flex()
                .flex_row()
                .items_center()
                .gap(space::SM)
                .px(space::SM)
                .py(space::XS)
                .when(active, |this| this.bg(theme.hover_fill()))
                .hover(|style| style.bg(theme.hover_fill()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.reveal(crumbs.clone(), cx);
                    window.focus(&this.focus, cx);
                }))
                .child(div().flex_shrink_0().w(px(2.)).h(space::XL).bg(accent))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(text::BODY)
                                .text_color(theme.bright)
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(text::CAPTION)
                                .text_color(theme.secondary.opacity(0.8))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(detail),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(space::XS)
                        .flex_shrink_0()
                        .w(size::ROW_BAR)
                        .child(
                            div()
                                .text_size(text::BODY)
                                .text_color(theme.bright)
                                .child(human_bytes(candidate.bytes)),
                        )
                        .child(widgets::bar(
                            candidate.bytes as f32 / largest.max(1) as f32,
                            accent,
                            cx,
                        )),
                ),
        );
    }
    section
}

/// A finding's title, as the last two parts of its path, and why it is on
/// the list.
fn insight_text(app: &Disktree, candidate: &Candidate) -> (String, String) {
    let tree = app.tree();
    let chain = tree
        .map_or_else(Vec::new, |tree| tree.resolve_chain(&candidate.crumbs));
    let names: Vec<&str> =
        chain.iter().skip(1).map(|node| &*node.name).collect();
    let tail = names[names.len().saturating_sub(2)..].join("/");
    match &candidate.finding {
        Finding::Reclaimable(reason) => (tail, reason.label().to_string()),
        Finding::Worktrees { count, oldest_days } => (
            tail,
            tr_format!(
                "{count} worktree{} \u{00b7} oldest {oldest_days} d",
                "{count} 个工作树{} · 最早修改于 {oldest_days} 天前",
                if *count == 1 { "" } else { tr("s", "") }
            ),
        ),
        Finding::StaleExperiments { count } => (
            tr_format!(
                "{tail} > {STALE_DAYS} days",
                "{tail} 超过 {STALE_DAYS} 天未修改"
            ),
            tr_format!(
                "{count} experiment{} untouched",
                "{count} 个实验目录{}未修改",
                if *count == 1 { "" } else { tr("s", "") }
            ),
        ),
    }
}

/// What is queued for removal, each with a way off the list.
fn marked_section(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    let plan = app.plan();
    let count = app.marks.len();
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(widgets::eyebrow(
            if count == 0 {
                tr("Marked", "已标记").to_string()
            } else {
                tr_format!("Marked · {count}", "已标记 · {count} 项")
            },
            cx,
        ))
        .when(count > 0, |this| {
            this.child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(theme.secondary)
                    .child(human_bytes(plan.bytes())),
            )
        });
    let mut section = div().flex().flex_col().gap(space::XS).child(header);
    if count == 0 {
        return section.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr(
                    "Space marks the tile you point at",
                    "按空格标记鼠标指向的方块",
                )),
        );
    }
    for (index, item) in app.marks.items().iter().take(MARKED_ROWS).enumerate()
    {
        let category = app
            .crumbs_for_path(&item.path)
            .and_then(|crumbs| app.node_at(&crumbs))
            .map_or(Category::Other, |node| node.category);
        let path = item.path.clone();
        section = section.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(space::SM)
                .text_size(text::CAPTION)
                .child(
                    div()
                        .flex_shrink_0()
                        .size(space::SM)
                        .rounded_full()
                        .bg(palette::category_accent(theme, category)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(theme.foreground)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(app.display_path(&item.path)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(theme.secondary)
                        .child(human_bytes(item.bytes)),
                )
                .child(
                    div()
                        .id(ElementId::Name(format!("unmark-{index}").into()))
                        .flex_shrink_0()
                        .px(space::XS)
                        .text_color(theme.secondary.opacity(0.7))
                        .hover(|style| style.text_color(theme.danger))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.unmark(&path, cx);
                            window.focus(&this.focus, cx);
                        }))
                        .child("\u{00d7}"),
                ),
        );
    }
    if count > MARKED_ROWS {
        section = section.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr_format!(
                    "+{} more on the review screen",
                    "另有 {} 项，可在复核页面查看",
                    count - MARKED_ROWS
                )),
        );
    }
    if !plan.covered.is_empty() || !plan.blocked.is_empty() {
        section = section.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr_format!(
                    "{} nested \u{00b7} {} kept back",
                    "{} 项包含在上级目录中 · 保留 {} 项",
                    plan.covered.len(),
                    plan.blocked.len()
                )),
        );
    }
    section
}

/// Marked rows the panel lists before pointing at the review screen.
const MARKED_ROWS: usize = 6;

/// The last thing that happened, or a scan error, above the disk.
fn notice_line(app: &Disktree, theme: &Theme, cx: &App) -> Option<Div> {
    let (message, color) = if let Some(error) = &app.scan_error {
        (error.clone(), theme.danger)
    } else {
        let (message, status) = app.notice.as_ref()?;
        (message.clone(), widgets::alert_color(*status, cx))
    };
    Some(
        div()
            .px(space::SM)
            .py(space::XS)
            .border_1()
            .border_color(color.opacity(0.5))
            .text_color(color)
            .text_size(text::CAPTION)
            .child(message),
    )
}

/// Why folders were unreadable on macOS, and the one place to fix it.
///
/// Only once the scan has hit something it could not read and the process is
/// known to lack Full Disk Access: an unreadable folder has other causes, and
/// the hint must not nag when it would not help. A grant needs a relaunch, and
/// started from a terminal it is the terminal that needs it.
fn privacy_line(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Option<Div> {
    if app.progress.errors == 0 || app.full_disk_access != Some(false) {
        return None;
    }
    let color = theme.warning;
    let errors = app.progress.errors;
    let noun = if errors == 1 {
        tr("item", "项")
    } else {
        tr("items", "项")
    };
    Some(
        div()
            .flex()
            .flex_col()
            .gap(space::SM)
            .px(space::SM)
            .py(space::SM)
            .border_1()
            .border_color(color.opacity(0.5))
            .text_size(text::CAPTION)
            .child(div().text_color(color).child(tr_format!(
                "macOS kept {} {noun} unreadable. Give disktree Full Disk \
                 Access, or your terminal if you started it there, then \
                 reopen it.", "macOS 限制了 {} {noun}的读取。请为 disktree 授予“完全磁盘访问权限”，若从终端启动，请为终端授权，然后重新打开。",
                widgets::human_count(errors)
            )))
            .child(
                button(
                    "privacy",
                    tr("Open Privacy Settings", "打开隐私设置"),
                    ButtonVariant::Outline,
                    cx,
                )
                .tab_stop(false)
                .justify_center()
                .on_click(cx.listener(
                    |this, _, window, cx| {
                        cx.open_url(
                            disktree_core::access::FULL_DISK_ACCESS_SETTINGS,
                        );
                        window.focus(&this.focus, cx);
                    },
                )),
            ),
    )
}

/// The faster, fuller scan an administrator gets on Windows, and the way to
/// it. Only where it would help: on a whole NTFS drive walked without `-l`,
/// which is then read from its file table instead, or once the walk was
/// refused something. Hidden once asked, and while a removal runs, which a
/// restart would cut short.
fn administrator_line(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Option<Div> {
    if app.remote.is_some()
        || app.administrator != Some(false)
        || app.restarting
        || app.run.is_some()
    {
        return None;
    }
    let errors = app.progress.errors;
    let message = if errors > 0 {
        let noun = if errors == 1 {
            tr("item", "项")
        } else {
            tr("items", "项")
        };
        // With `-l` the elevated copy walks too: only the reading is gained.
        let faster = if app.options.follow_links {
            ""
        } else {
            tr(
                ", and a whole drive several times faster",
                "，整盘扫描还可加快数倍",
            )
        };
        tr_format!(
            "Windows kept {} {noun} unreadable. Run as administrator to read \
             them{faster}.",
            "Windows 限制了 {} {noun}的读取。以管理员身份运行可读取这些内容{faster}。",
            widgets::human_count(errors)
        )
    } else if app.file_table && !app.options.follow_links {
        tr(
            "Run as administrator to read the whole drive from its file table: \
         several times faster than this walk.",
            "以管理员身份运行可直接读取整盘的文件表，比逐目录扫描快数倍。",
        )
        .to_owned()
    } else {
        return None;
    };
    // Marks live only in this process; the new one starts without them.
    let message = if app.marks.is_empty() {
        message
    } else {
        tr_format!(
            "{message} Restarting drops the marks.",
            "{message} 重启将清除已有标记。"
        )
    };
    let color = theme.warning;
    Some(
        div()
            .flex()
            .flex_col()
            .gap(space::SM)
            .px(space::SM)
            .py(space::SM)
            .border_1()
            .border_color(color.opacity(0.5))
            .text_size(text::CAPTION)
            .child(div().text_color(color).child(message))
            .child(
                button(
                    "administrator",
                    tr("Restart as Administrator", "以管理员身份重新启动"),
                    ButtonVariant::Outline,
                    cx,
                )
                .tab_stop(false)
                .justify_center()
                .on_click(cx.listener(
                    |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.restart_as_administrator(cx);
                    },
                )),
            ),
    )
}

/// Free space on the volume now, and after the marks go.
fn disk_section(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    let device = app.device.clone().unwrap_or_default();
    // The disk header doubles as the way to another volume: it opens the
    // picker, like `V` does. A plain label would hide that the scan can move.
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::SM)
        .child(widgets::eyebrow(tr("Disk", "磁盘"), cx))
        .child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary.opacity(0.6))
                .child(device),
        )
        .child(div().flex_1())
        .child(
            button(
                "volumes",
                tr("Switch…", "切换…"),
                ButtonVariant::Outline,
                cx,
            )
            .tab_stop(false)
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_volumes(cx);
                this.apply_focus(window, cx);
            })),
        );
    let mut section = div().flex().flex_col().gap(space::SM).child(header);
    let Some(space_info) = app.space else {
        return section.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr(
                    "Free space is not available here",
                    "此处无法获取可用空间",
                )),
        );
    };
    let plan = app.plan();
    // The meter measures this volume, so it projects only the marks whose
    // bytes come back to it; the rest is said, never added.
    let reclaiming = plan.reclaim();
    let after = space_info.after_removing(reclaiming);
    let highlight = palette::highlight(theme);
    let (number, unit) =
        widgets::split_size(&human_bytes(space_info.available));
    let total = space_info.total.max(1) as f32;
    let used_now = (space_info.used() as f32 / total).clamp(0.0, 1.0);
    let used_after = (after.used() as f32 / total).clamp(0.0, used_now);

    section = section.child(
        div()
            .flex()
            .flex_row()
            .items_end()
            .child(widgets::measure(
                number,
                text::FIGURE,
                tr_format!("{unit} free", "{unit} 可用"),
                text::BODY,
                cx,
            ))
            .child(div().flex_1())
            .when(reclaiming > 0, |this| {
                // Lifted like the unit beside the figure, onto its baseline.
                this.child(
                    div()
                        .text_size(text::TITLE)
                        .line_height(text::TITLE)
                        .pb(gpui_kit::Rems(
                            (text::FIGURE.0 - text::TITLE.0) * 0.2,
                        ))
                        .text_color(highlight)
                        .child(tr_format!(
                            "→ {} free",
                            "→ {} 可用",
                            human_bytes(after.available)
                        )),
                )
            }),
    );
    // Used space from the left; the slice the marks give back is the hatched
    // end of it, so the gap it leaves is exactly what comes back.
    section = section.child(
        div()
            .relative()
            .w_full()
            .h(space::SM)
            .bg(theme.foreground.opacity(0.08))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(relative(used_after))
                    .bg(theme.foreground.opacity(0.28)),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(used_after))
                    .top_0()
                    .h_full()
                    .w(relative(used_now - used_after))
                    .bg(highlight.opacity(0.25))
                    .child(
                        div()
                            .size_full()
                            .bg(pattern_slash(highlight, 1.0, 3.0)),
                    ),
            ),
    );
    if let Some(left_out) = not_counted(&plan) {
        section = section.child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr_format!(
                    "not counted here: {left_out}",
                    "未计入当前卷：{left_out}"
                )),
        );
    }
    section
        .child(
            div()
                .flex()
                .flex_row()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr_format!(
                    "{} used",
                    "已用 {}",
                    human_bytes(space_info.used())
                ))
                .child(div().flex_1())
                .child(tr_format!(
                    "{} total",
                    "总计 {}",
                    human_bytes(space_info.total)
                )),
        )
        .children(
            (!app.marks.is_empty())
                .then(|| review_button(app, reclaiming, theme, cx)),
        )
}

/// What the volume meter leaves out, and why, when it leaves anything out:
/// bytes marked on another volume come back there, and bytes no volume can
/// be found for are not claimed at all. `None` when every marked byte is
/// this volume's, which is the usual case.
fn not_counted(plan: &Plan) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if plan.foreign() > 0 {
        parts.push(tr_format!(
            "{} on other volumes",
            "{} 位于其他卷",
            human_bytes(plan.foreign())
        ));
    }
    if plan.unattributed() > 0 {
        parts.push(tr_format!(
            "{} could not be placed",
            "{} 无法确定所属卷",
            human_bytes(plan.unattributed())
        ));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The way to the review screen, where the saving is: it says what is
/// marked and what it frees, so the number that matters is the thing to
/// press. Outlined in the highlight, so it does not compete with the filled
/// "Mark for removal" above it.
fn review_button(
    app: &Disktree,
    reclaiming: u64,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> impl IntoElement {
    let highlight = palette::highlight(theme);
    let count = app.marks.len();
    div()
        .id("review")
        .flex()
        .flex_row()
        .items_center()
        .gap(space::SM)
        .mt(space::XS)
        .px(space::MD)
        .py(space::SM)
        .border_1()
        .border_color(highlight)
        .bg(highlight.opacity(0.1))
        .hover(move |style| style.bg(highlight.opacity(0.18)))
        .active(move |style| style.bg(highlight.opacity(0.26)))
        .on_click(cx.listener(|this, _, window, cx| {
            this.screen = Screen::Review;
            cx.notify();
            window.focus(&this.focus, cx);
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(text::BODY)
                .text_color(highlight)
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(tr_format!(
                    "Review {count} marked · frees {}…",
                    "复核 {count} 个标记项 · 可释放 {}…",
                    human_bytes(reclaiming)
                )),
        )
        .child(gpui_omarchy::keycap("c", cx))
}

// ── key bar ─────────────────────────────────────────────────────────────

/// The keys, quietly: outlines and light labels, there when needed. The key
/// to every other key and the scan's own numbers hold the trailing edge.
fn key_bar(app: &Disktree, theme: &Theme, cx: &App) -> Div {
    // Most useful first, so a narrow window clips the least useful.
    let hints: [(&str, &str); 11] = [
        ("space", tr("mark", "标记")),
        ("enter", tr("open", "打开")),
        ("\u{232b}", tr("up", "上一级")),
        ("c", tr("review", "复核")),
        ("hjkl", tr("move", "移动")),
        (tr("/", "筛选"), "filter"),
        (tr("[ ]", "深度"), "depth"),
        ("t", tr("mode", "显示模式")),
        (tr("0", "重置"), "reset"),
        ("v", tr("volumes", "存储卷")),
        ("r", tr("rescan", "重扫")),
    ];
    let mut lane = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::LG)
        .flex_1()
        .min_w_0()
        .overflow_hidden();
    for (keys, label) in hints {
        lane = lane.child(widgets::hint(keys, label, cx).flex_shrink_0());
    }

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::LG)
        .px(space::LG)
        .py(space::XS)
        .border_t_1()
        .border_color(theme.divider())
        .child(lane);
    if (app.view.scale - 1.0).abs() > 0.01 {
        row = row.child(
            div()
                .flex_shrink_0()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(format!("{:.1}\u{00d7}", app.view.scale)),
        );
    }
    let scan = if app.is_indexing() {
        tr("Indexing · incomplete", "正在建立索引 · 尚未完成").to_string()
    } else if app.progress.cancelled {
        tr_format!(
            "scan cancelled \u{00b7} {} entries \u{00b7} r scans again",
            "扫描已取消 · {} 项 · 按 r 重扫",
            widgets::human_count(app.progress.files)
        )
    } else {
        let elapsed = app.scan_elapsed.map_or_else(String::new, |time| {
            tr_format!(" \u{00b7} {:.1} s", " · {:.1} 秒", time.as_secs_f32())
        });
        tr_format!(
            "scan {} entries{elapsed}",
            "已扫描 {} 项{elapsed}",
            widgets::human_count(app.progress.files)
        )
    };
    row.child(
        widgets::hint(tr("?", "全部快捷键"), "all keys", cx).flex_shrink_0(),
    )
    .child(
        div()
            .flex_shrink_0()
            .text_size(text::CAPTION)
            .text_color(theme.secondary.opacity(0.7))
            .child(scan),
    )
}

/// What the viewport shows while the first scan is running.
fn scanning_panel(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    let error = app.scan_error.as_ref();
    div()
        .debug_selector(move || {
            if error.is_some() {
                "scan-error"
            } else {
                "scan-reading"
            }
            .into()
        })
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_start()
        .justify_start()
        .p(space::XL)
        .gap(space::MD)
        .bg(theme.inset)
        .text_size(text::BODY)
        .text_color(theme.secondary)
        .child(if error.is_some() {
            tr("Scan failed", "扫描失败")
        } else if app.progress.cancelled {
            tr("Indexing stopped", "索引已停止")
        } else {
            tr(
                "Waiting for the first indexed entries…",
                "正在等待首批索引结果…",
            )
        })
        .children(error.map(|error| {
            div()
                .max_w(size::HELP)
                .text_color(theme.danger)
                .child(error.clone())
        }))
        .when(!app.is_indexing(), |panel| {
            panel.child(
                button(
                    "scan-again",
                    tr("Scan again", "重新扫描"),
                    ButtonVariant::Outline,
                    cx,
                )
                .on_click(cx.listener(
                    |this, _, window, cx| {
                        this.start_scan(cx);
                        window.focus(&this.focus, cx);
                    },
                )),
            )
        })
}

/// Narrow windows retain the essential counters in a compact footer.
fn indexing_compact(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    div()
        .debug_selector(|| "indexing-compact".into())
        .flex()
        .items_center()
        .gap(space::MD)
        .min_w_0()
        .text_size(text::BODY)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme.mono_font.clone())
                .child(tr_format!(
                    "{} files",
                    "{} 个文件",
                    widgets::human_count(app.progress.files)
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme.mono_font.clone())
                .child(tr_format!(
                    "{} measured",
                    "已统计 {}",
                    human_bytes(app.progress.bytes)
                )),
        )
        .child(
            button(
                "cancel-scan",
                tr("Stop", "停止"),
                ButtonVariant::Outline,
                cx,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.cancel_scan(cx);
                window.focus(&this.focus, cx);
            })),
        )
}

/// Progress has one owner. Stable rows and mono values prevent digit,
// unit and path changes from pushing the rest of the screen around.
/// Dense, unified scan status card used for both initial cold indexing and
/// background cache refreshes. Every row uses fixed heights and equal flex
/// columns so live counters and long paths never shift the sidebar layout.
fn indexing_progress(
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    let elapsed = app.scan_started.map_or(0, |at| at.elapsed().as_secs());
    let (heading, why) = app.scan_activity_summary().unwrap_or_else(|| {
        (
            if app.is_refreshing() {
                tr("Refreshing", "正在刷新").into()
            } else {
                tr("Scanning", "正在扫描").into()
            },
            if app.remote.is_some() {
                app.remote_progress.stage.label().to_owned()
            } else {
                tr("Reading this computer", "正在读取本机").into()
            },
        )
    });
    let meta_badge = if app.progress.errors > 0 {
        tr_format!(
            "{elapsed} s · {} err",
            "{elapsed} 秒 · {} 处错误",
            widgets::human_count(app.progress.errors)
        )
    } else {
        tr_format!("{elapsed} s", "{elapsed} 秒")
    };
    let path = if app.remote.is_some() {
        app.remote_progress.directory.as_deref()
    } else {
        app.active_scan_path.as_deref().or_else(|| {
            app.scan_preview
                .as_ref()
                .and_then(|preview| preview.directory.as_deref())
        })
    };
    let full_path = path.map_or_else(
        || tr("Waiting for first directory…", "正在等待首个目录…").into(),
        |path| path.display().to_string(),
    );
    // Split by the scanned machine's rules: a Unix host's `a\b` is one name.
    let names = path.map(|path| app.path_style().names(path));
    let names = names.as_deref().unwrap_or_default();
    let short_path = if names.len() > 3 {
        format!("…/{}", names[names.len() - 3..].join("/"))
    } else {
        full_path.clone()
    };

    let stat = |label: &'static str, value: String, id: &'static str| {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .debug_selector(move || id.into())
                    .h(size::PROGRESS_ROW)
                    .truncate()
                    .font_family(theme.mono_font.clone())
                    .text_size(text::BODY)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.bright)
                    .child(value),
            )
            .child(
                div()
                    .h(size::PROGRESS_ROW)
                    .truncate()
                    .text_size(text::CAPTION)
                    .text_color(theme.secondary)
                    .child(label),
            )
    };

    div()
        .debug_selector(|| "indexing-progress".into())
        .flex()
        .flex_col()
        .min_w_0()
        .gap(space::XS)
        .p(space::MD)
        .bg(theme.inset)
        .border_1()
        .border_color(theme.divider())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(space::SM)
                .h(size::PROGRESS_ROW)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(space::XS)
                        .min_w_0()
                        .flex_1()
                        .child(
                            gpui_omarchy::icon(
                                gpui_omarchy::IconName::RotateCw,
                            )
                            .size(icon::SM)
                            .text_color(theme.accent)
                            .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(widgets::eyebrow(heading, cx)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(theme.mono_font.clone())
                                .text_size(text::CAPTION)
                                .text_color(theme.secondary)
                                .child(format!("· {meta_badge}")),
                        ),
                )
                .child(with_tooltip(
                    button(
                        "cancel-scan",
                        tr("Stop", "停止"),
                        ButtonVariant::Outline,
                        cx,
                    )
                    .tab_stop(false)
                    .px(space::XS)
                    .py(space::XXS)
                    .on_click(cx.listener(
                        |this, _, window, cx| {
                            this.cancel_scan(cx);
                            window.focus(&this.focus, cx);
                        },
                    )),
                    tr("Stop scan · Esc", "停止扫描 · Esc"),
                )),
        )
        .child(
            div()
                .h(size::PROGRESS_ROW)
                .min_w_0()
                .truncate()
                .text_size(text::CAPTION)
                .text_color(theme.foreground)
                .child(why),
        )
        .when_some(app.auth_url.clone(), |panel, url| {
            panel.child(
                button(
                    "indexing-auth-link",
                    tr("Open login link", "打开登录链接"),
                    ButtonVariant::Outline,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    cx.open_url(&url);
                }),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .gap(space::SM)
                .pt(space::XXS)
                .child(stat(
                    tr("Measured", "已统计"),
                    human_bytes(app.progress.bytes),
                    "indexing-bytes",
                ))
                .child(stat(
                    tr("Files", "文件数"),
                    widgets::human_count(app.progress.files),
                    "indexing-files",
                ))
                .child(stat(
                    tr("Dirs", "目录数"),
                    widgets::human_count(app.progress.dirs),
                    "indexing-dirs",
                )),
        )
        .child(with_tooltip(
            div()
                .id("indexing-directory")
                .debug_selector(|| "scan-directory".into())
                .h(size::PROGRESS_ROW)
                .min_w_0()
                .truncate()
                .font_family(theme.mono_font.clone())
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(short_path),
            full_path,
        ))
}

fn find_field(app: &Disktree, theme: &Theme) -> Div {
    let applied = app.find.is_applied();
    let editing = app.find.is_editing();
    let query = app.find.query();
    // What the text matches, said beside it as it is typed, and what Enter
    // and Escape will do with it.
    let (summary, hint) = match app.find.matches() {
        None if app.find.is_searching() => {
            (tr("searching…", "正在搜索…").to_string(), "")
        }
        None => (String::new(), tr("type to filter", "输入名称筛选")),
        Some(matches) if matches.count == 0 => (
            tr("no matches", "无匹配项").to_string(),
            tr("esc clears", "Esc 清除"),
        ),
        Some(matches) => (
            tr_format!(
                "{} match{} · {}",
                "{} 个匹配项{} · {}",
                widgets::human_count(matches.count as u64),
                if matches.count == 1 { tr("", "") } else { "es" },
                human_bytes(matches.bytes)
            ),
            if applied {
                tr("esc clears", "Esc 清除")
            } else {
                tr("enter shows only these", "Enter 仅显示匹配项")
            },
        ),
    };
    let highlight = palette::highlight(theme);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::SM)
        .px(space::SM)
        .py(space::XS)
        .min_w_0()
        .border_1()
        .border_color(if editing {
            theme.accent
        } else if applied {
            highlight
        } else {
            theme.control_border()
        })
        .bg(theme.normal_fill())
        .text_size(text::BODY)
        .child(
            gpui_omarchy::icon(gpui_omarchy::IconName::Search)
                .size(icon::SM)
                .text_color(if applied { highlight } else { theme.secondary }),
        )
        .child(if query.is_empty() {
            div()
                .text_color(theme.secondary.opacity(0.7))
                .child(tr("Filter by name", "按名称筛选"))
        } else {
            div().text_color(theme.bright).child(query.to_owned())
        })
        .when(!summary.is_empty(), |this| {
            this.child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(if applied {
                        highlight
                    } else {
                        theme.secondary
                    })
                    .whitespace_nowrap()
                    .child(summary),
            )
        })
        .child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary.opacity(0.6))
                .whitespace_nowrap()
                .child(hint),
        )
}

fn short_name(path: &std::path::Path, style: PathStyle) -> String {
    style.file_name(path).map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The marked ancestor of a path, if any, so the UI can explain nesting.
fn marks_ancestor(
    app: &Disktree,
    path: Option<&std::path::Path>,
) -> Option<String> {
    let path = path?;
    app.marks
        .items()
        .iter()
        .filter(|item| app.path_style().is_below(path, &item.path))
        .map(|item| short_name(&item.path, app.path_style()))
        .next()
}

// ── review ──────────────────────────────────────────────────────────────

fn review(
    app: &Disktree,
    window: &mut Window,
    cx: &mut Context<'_, Disktree>,
) -> Div {
    let theme = cx.omarchy().clone();
    let plan = app.plan();
    let items: Vec<Target> = app.marks.items().to_vec();
    let covered: Vec<Target> = plan.covered.clone();
    let blocked = plan.blocked.clone();

    let mut list = div()
        .id("marked-list")
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .overflow_y_scroll()
        .border_1()
        .border_color(theme.border)
        .bg(theme.inset);

    if items.is_empty() {
        list = list.child(
            div().p(space::XXL).text_color(theme.secondary).child(tr(
                "Nothing is marked. Go back and mark what should go.",
                "暂无标记项。请返回并标记要清理的项目。",
            )),
        );
    }

    for (index, item) in items.iter().take(LIST_LIMIT).enumerate() {
        let is_covered =
            covered.iter().any(|covered| covered.path == item.path);
        let blocked_reason = blocked
            .iter()
            .find(|blocked| blocked.path == item.path)
            .map(|blocked| blocked.reason.clone());
        list = list.child(mark_row(
            index,
            item,
            is_covered,
            blocked_reason,
            app,
            &theme,
            cx,
        ));
    }
    if items.len() > LIST_LIMIT {
        list = list.child(
            div()
                .px(space::MD)
                .py(space::SM)
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr_format!(
                    "{} more are marked and will be removed too. Unmark them in the treemap.", "另外 {} 个标记项也会被清理。如需保留，请在矩形树图中取消标记。",
                    items.len() - LIST_LIMIT
                )),
        );
    }

    let summary = review_summary(app, &plan, &theme, window, cx);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(screen_header(
            tr("Review", "复核"),
            &tr_format!(
                "{} marked \u{00b7} {} to free",
                "已标记 {} 项 · 可释放 {}",
                app.marks.len(),
                human_bytes(plan.bytes())
            ),
            &theme,
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(space::LG)
                .p(space::LG)
                .flex_1()
                .min_h_0()
                .child(list)
                .child(summary),
        )
        .child(review_footer(app, &theme, cx))
}

/// One marked path. Lanes are fixed, so names, bars and sizes line up down
/// the list and sizes can be compared by eye.
fn mark_row(
    index: usize,
    item: &Target,
    covered: bool,
    blocked: Option<String>,
    app: &Disktree,
    theme: &Theme,
    cx: &Context<'_, Disktree>,
) -> Div {
    let root_value = app.tree().map_or(0, |tree| tree.bytes);
    let path_text = app.display_path(&item.path);
    let color = if blocked.is_some() || covered {
        theme.secondary
    } else {
        theme.foreground
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::MD)
        .px(space::MD)
        .py(space::SM)
        .border_b_1()
        .border_color(theme.divider())
        .child(
            gpui_omarchy::icon(if item.is_dir {
                gpui_omarchy::IconName::FolderOpen
            } else {
                gpui_omarchy::IconName::File
            })
            .size(icon::SM)
            .flex_shrink_0()
            .text_color(theme.secondary),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(space::XXS)
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .min_w_0()
                        .text_color(color)
                        .child(short_name(&item.path, app.path_style())),
                )
                .child(
                    div()
                        .text_size(text::CAPTION)
                        .text_color(theme.secondary)
                        .child(path_text),
                ),
        )
        .children(covered.then(|| {
            widgets::chip(
                tr("Inside a marked directory", "位于已标记的目录中"),
                theme.secondary,
                cx,
            )
        }))
        .children(
            blocked.map(|reason| widgets::chip(reason, theme.warning, cx)),
        )
        .child(div().w(size::SHARE_LANE).flex_shrink_0().child(
            widgets::glyph_bar(
                item.bytes,
                root_value.max(1),
                8,
                theme.secondary,
                cx,
            ),
        ))
        .child(
            // Comparable numbers right-align.
            div()
                .w(size::SIZE_LANE)
                .flex_shrink_0()
                .flex()
                .justify_end()
                .text_color(theme.bright)
                .child(human_bytes(item.bytes)),
        )
        .child(
            button(
                ElementId::Name(SharedString::from(format!("unmark-{index}"))),
                tr("Unmark", "取消标记"),
                ButtonVariant::Outline,
                cx,
            )
            .on_click(cx.listener({
                let path = item.path.clone();
                move |this, _, _, cx| this.unmark(&path.clone(), cx)
            })),
        )
}

fn review_summary(
    app: &Disktree,
    plan: &disktree_core::removal::Plan,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<'_, Disktree>,
) -> Div {
    // What comes back to the volume on screen, which is all its meter can
    // project; the totals below say what the removal does in full.
    let reclaiming = plan.reclaim();
    // The part of the saving that lands elsewhere, said rather than added to
    // this volume's projection, so the two numbers cannot be confused.
    let left_out = not_counted(plan).map(|left_out| {
        widgets::row(tr("Not counted here", "未计入当前卷"), left_out, cx)
    });
    let trash = app.trash_backend.is_available();

    // One silhouette for one either-or choice, reversible option first.
    let entity = cx.entity().downgrade();
    let mode = button_group(
        "removal-mode",
        vec![
            ChoiceItem::new("trash", tr("Move to trash", "移到回收站"))
                .disabled(!trash),
            ChoiceItem::new("permanent", tr("Delete permanently", "永久删除")),
        ],
        Some(usize::from(app.removal_mode == RemovalMode::Permanent)),
        move |index, _, cx| {
            let _ = entity.update(cx, |this, cx| {
                this.removal_mode = if index == 0 {
                    RemovalMode::Trash
                } else {
                    RemovalMode::Permanent
                };
                cx.notify();
            });
        },
        window,
        cx,
    );

    let explanation = if app.remote.is_some() {
        tr("Read-only SSH session. Export the selection; nothing is \
         deleted here. Free space is sampled at scan time.", "SSH 会话为只读。你可以导出选中项，远程文件不会被删除。可用空间以扫描时的数据为准。")
            .to_string()
    } else {
        match app.removal_mode {
            RemovalMode::Trash => tr_format!(
                "Recoverable from the trash until it is emptied. Uses {}.",
                "清空回收站前可以恢复。使用的回收站：{}。",
                app.trash_backend.label()
            ),
            RemovalMode::Permanent => tr(
                "Deleted at once, like rm -rf. Nothing is recoverable.",
                "类似 rm -rf，立即永久删除，无法恢复。",
            )
            .to_string(),
        }
    };

    let mut panel = div()
        .flex()
        .flex_col()
        .gap(space::XL)
        .w(size::REVIEW_SUMMARY)
        .flex_shrink_0()
        .p(space::LG)
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(space::SM)
                .child(widgets::section(tr("What happens", "清理方式"), cx))
                .children(app.remote.is_none().then_some(mode))
                .child(
                    div()
                        .text_size(text::CAPTION)
                        .text_color(theme.secondary)
                        .child(explanation),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(space::SM)
                .child(widgets::section(tr("Totals", "汇总"), cx))
                .child(widgets::row(
                    tr("Marked", "已标记"),
                    format!("{}", app.marks.len()),
                    cx,
                ))
                .child(widgets::row(
                    tr("Acted on", "直接清理"),
                    format!("{}", plan.targets.len()),
                    cx,
                ))
                .child(widgets::row(
                    tr("Nested, go with a parent", "随上级目录清理"),
                    format!("{}", plan.covered.len()),
                    cx,
                ))
                .child(widgets::row(
                    tr("Kept back", "保留"),
                    format!("{}", plan.blocked.len()),
                    cx,
                ))
                .child(widgets::row(
                    tr("Space freed", "将释放的空间"),
                    human_bytes(plan.bytes()),
                    cx,
                ))
                .children(left_out),
        );

    if let Some(volume) = app.space {
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap(space::SM)
                .child(widgets::section(tr("Volume", "存储卷"), cx))
                .child(widgets::space_meter(volume, reclaiming, cx)),
        );
    }

    if !plan.blocked.is_empty() {
        let mut blocked = div().flex().flex_col().gap(space::XS);
        for item in plan.blocked.iter().take(6) {
            blocked = blocked.child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(theme.warning)
                    .child(format!(
                        "{}: {}",
                        short_name(&item.path, app.path_style()),
                        item.reason
                    )),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap(space::XS)
                .child(widgets::section(tr("Kept back", "保留项"), cx))
                .child(blocked),
        );
    }

    panel
        .child(div().flex_1())
        .children(notice_line(app, theme, cx))
        .child(export_controls(plan, cx))
        .children(app.remote.is_none().then(|| commit_controls(app, plan, cx)))
}

/// The list handed on instead of acted on: saved as paths, or copied as a
/// prompt for a coding agent to do the cleanup with care.
fn export_controls(
    plan: &disktree_core::removal::Plan,
    cx: &Context<'_, Disktree>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .justify_end()
        .gap(space::SM)
        .child(
            button(
                "save-list",
                tr("Save list\u{2026}", "保存清单…"),
                ButtonVariant::Secondary,
                cx,
            )
            .disabled(plan.is_empty())
            .on_click(cx.listener(|this, _, _, cx| {
                this.save_delete_list(cx);
            })),
        )
        .child(
            button(
                "copy-prompt",
                tr("Copy as prompt", "复制为提示词"),
                ButtonVariant::Secondary,
                cx,
            )
            .disabled(plan.is_empty())
            .on_click(cx.listener(|this, _, _, cx| {
                this.copy_agent_prompt(cx);
            })),
        )
        .child(
            button(
                "save-script",
                tr("Save delete script…", "保存删除脚本…"),
                ButtonVariant::Secondary,
                cx,
            )
            .disabled(plan.is_empty())
            .on_click(cx.listener(|this, _, _, cx| {
                this.save_delete_script(cx);
            })),
        )
        .child(
            button(
                "copy-script",
                tr("Copy delete script", "复制删除脚本"),
                ButtonVariant::Secondary,
                cx,
            )
            .disabled(plan.is_empty())
            .on_click(cx.listener(|this, _, _, cx| {
                this.copy_delete_script(cx);
            })),
        )
}

/// The screen's one commitment. Moving to the trash is the default commit,
/// so it is the primary action; a permanent deletion is destructive, so it is
/// the danger action and asks first, which its ellipsis promises.
fn commit_controls(
    app: &Disktree,
    plan: &disktree_core::removal::Plan,
    cx: &Context<'_, Disktree>,
) -> Div {
    let count = plan.targets.len();
    let noun = if count == 1 {
        tr("item", "项")
    } else {
        tr("items", "项")
    };
    let (label, variant) = match app.removal_mode {
        RemovalMode::Trash => (
            tr_format!(
                "Move {count} {noun} to trash",
                "将 {count} {noun}移到回收站"
            ),
            ButtonVariant::Primary,
        ),
        RemovalMode::Permanent => (
            tr_format!("Delete {count} {noun}\u{2026}", "删除 {count} {noun}…"),
            ButtonVariant::Danger,
        ),
    };
    let unavailable = plan.is_empty()
        || (app.removal_mode == RemovalMode::Trash
            && !app.trash_backend.is_available());

    div()
        .flex()
        .flex_row()
        .justify_end()
        .gap(space::SM)
        .child(
            button("back", tr("Back", "返回"), ButtonVariant::Secondary, cx)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.screen = Screen::Explore;
                    cx.notify();
                    window.focus(&this.focus, cx);
                })),
        )
        .child(
            button("commit", label, variant, cx)
                .disabled(unavailable)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.commit(cx);
                    this.apply_focus(window, cx);
                })),
        )
}

fn review_footer(app: &Disktree, theme: &Theme, cx: &App) -> Div {
    let commit = match app.removal_mode {
        RemovalMode::Trash => tr("move to trash", "移到回收站"),
        RemovalMode::Permanent => tr("delete\u{2026}", "删除…"),
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::LG)
        .px(space::LG)
        .py(space::SM)
        .border_t_1()
        .border_color(theme.divider())
        .children(
            app.remote
                .is_none()
                .then(|| widgets::hint("enter", commit, cx)),
        )
        .children(
            app.remote
                .is_none()
                .then(|| widgets::hint("m", tr("trash", "回收站"), cx)),
        )
        .children(
            app.remote
                .is_none()
                .then(|| widgets::hint("p", tr("permanent", "永久删除"), cx)),
        )
        .child(widgets::hint("e", tr("save script", "保存脚本"), cx))
        .child(widgets::hint("y", tr("copy script", "复制脚本"), cx))
        .child(widgets::hint(tr("!", "取消全部标记"), "unmark all", cx))
        .child(widgets::hint("s", tr("save list", "保存清单"), cx))
        .child(widgets::hint("a", tr("copy as prompt", "复制为提示词"), cx))
        .child(widgets::hint("esc", tr("back", "返回"), cx))
        .child(div().flex_1())
        .child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr_format!(
                    "{} available",
                    "可用 {}",
                    app.space.map_or_else(
                        || "?".into(),
                        |space| human_bytes(space.available)
                    )
                )),
        )
}

// ── running ─────────────────────────────────────────────────────────────

fn running(app: &Disktree, cx: &gpui_kit::Context<'_, Disktree>) -> Div {
    let theme = cx.omarchy().clone();
    let summary = app.run_summary.clone();
    let done = summary.removed + summary.failed as u64;
    let progress = if summary.total == 0 {
        0.0
    } else {
        done as f32 / summary.total as f32
    };

    let mut log = div()
        .id("run-log")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .border_1()
        .border_color(theme.border)
        .bg(theme.inset);
    for (path, outcome) in app.run_log.iter().rev().take(200) {
        let ok = outcome.is_ok();
        log = log.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(space::SM)
                .px(space::MD)
                .py(space::XS)
                .text_size(text::CAPTION)
                .child(
                    gpui_omarchy::icon(if ok {
                        gpui_omarchy::IconName::Check
                    } else {
                        gpui_omarchy::IconName::X
                    })
                    .size(icon::SM)
                    .text_color(if ok {
                        theme.success
                    } else {
                        theme.danger
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(if ok {
                            theme.foreground
                        } else {
                            theme.danger
                        })
                        .child(short_name(path, app.path_style())),
                )
                .children(outcome.as_ref().err().map(|error| {
                    div()
                        .text_size(text::CAPTION)
                        .text_color(theme.warning)
                        .child(error.clone())
                })),
        );
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(screen_header(
            tr("Removing", "正在清理"),
            &tr_format!(
                "{} of {} done",
                "已完成 {} / {} 项",
                done,
                summary.total
            ),
            &theme,
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(space::MD)
                .p(space::LG)
                .flex_1()
                .min_h_0()
                .child(widgets::meter_row(
                    "progress",
                    tr_format!(
                        "{} removed · {} to free",
                        "已清理 {} · 预计释放 {}",
                        summary.removed,
                        human_bytes(summary.bytes)
                    ),
                    progress,
                    if app.removal_mode == RemovalMode::Permanent {
                        theme.danger
                    } else {
                        theme.accent
                    },
                    cx,
                ))
                .children(
                    app.space.map(|space| widgets::space_meter(space, 0, cx)),
                )
                .child(log),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(space::LG)
                .px(space::LG)
                .py(space::SM)
                .border_t_1()
                .border_color(theme.divider())
                .child(widgets::hint(
                    "esc",
                    tr("stop after the current item", "完成当前项后停止"),
                    cx,
                )),
        )
}

// ── done ────────────────────────────────────────────────────────────────

fn done(app: &Disktree, cx: &gpui_kit::Context<'_, Disktree>) -> Div {
    let theme = cx.omarchy().clone();
    let summary = app.run_summary.clone();
    let measured = match (app.space_baseline, app.space) {
        (Some(before), Some(after)) => Some(
            after
                .available
                .cast_signed()
                .saturating_sub(before.available.cast_signed()),
        ),
        _ => None,
    };

    let mut failures = div().flex().flex_col().gap(space::XXS);
    for (path, outcome) in app
        .run_log
        .iter()
        .filter(|(_, outcome)| outcome.is_err())
        .take(40)
    {
        failures = failures.child(
            div()
                .flex()
                .flex_row()
                .gap(space::SM)
                .text_size(text::CAPTION)
                .child(
                    div()
                        .text_color(theme.danger)
                        .child(short_name(path, app.path_style())),
                )
                .child(div().text_color(theme.secondary).child(
                    outcome.as_ref().err().cloned().unwrap_or_default(),
                )),
        );
    }

    let mut body = div()
        .flex()
        .flex_col()
        .gap(space::MD)
        .p(space::LG)
        .flex_1()
        .min_h_0()
        .child(
            div()
                .flex()
                .flex_row()
                .gap(space::XXL)
                .child(widgets::stat_colored(
                    tr("removed", "已清理"),
                    tr_format!("{} items", "{} 项", summary.removed),
                    theme.success,
                    cx,
                ))
                .child(widgets::stat(tr("bytes claimed", "清理项目占用"), human_bytes(summary.bytes), cx))
                .child(widgets::stat_colored(
                    tr("failed", "失败"),
                    format!("{}", summary.failed),
                    if summary.failed > 0 {
                        theme.danger
                    } else {
                        theme.secondary
                    },
                    cx,
                ))
                .children(measured.map(|delta| {
                    widgets::stat_colored(
                        tr("volume freed", "卷实际释放空间"),
                        if delta >= 0 {
                            format!("+{}", human_bytes(delta.unsigned_abs()))
                        } else {
                            format!("-{}", human_bytes(delta.unsigned_abs()))
                        },
                        if delta >= 0 { theme.success } else { theme.warning },
                        cx,
                    )
                })),
        )
        .child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr("The treemap is being re-scanned so the numbers on screen match the disk again.", "正在重新扫描，更新矩形树图中的磁盘数据。")),
        );

    if let Some(space) = app.space {
        body = body.child(widgets::space_meter(space, 0, cx));
    }
    if app.is_indexing() {
        body = body.child(widgets::meter_row(
            tr("re-scanning", "正在重新扫描"),
            tr_format!(
                "{} files",
                "{} 个文件",
                widgets::human_count(app.progress.files)
            ),
            0.0,
            theme.accent,
            cx,
        ));
    }
    if summary.failed > 0 {
        body = body
            .child(separator(cx))
            .child(widgets::section(
                tr("what could not be removed", "未能清理的项目"),
                cx,
            ))
            .child(failures);
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(screen_header(
            tr("Done", "完成"),
            tr("removal finished", "清理结束"),
            &theme,
            cx,
        ))
        .child(body)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(space::LG)
                .px(space::LG)
                .py(space::SM)
                .border_t_1()
                .border_color(theme.divider())
                .child(
                    // An acknowledgement: the result is already on screen.
                    button(
                        "continue",
                        tr("Done", "完成"),
                        ButtonVariant::Primary,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _, window, cx| {
                            this.screen = Screen::Explore;
                            cx.notify();
                            window.focus(&this.focus, cx);
                        },
                    )),
                )
                .child(widgets::hint("enter", tr("continue", "继续"), cx)),
        )
}

// ── shared ──────────────────────────────────────────────────────────────

fn screen_header(
    title: &str,
    subtitle: &str,
    theme: &Theme,
    cx: &gpui_kit::App,
) -> Div {
    let _ = cx;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(space::MD)
        .px(space::LG)
        .py(space::MD)
        .border_b_1()
        .border_color(theme.divider())
        .child(
            div()
                .text_size(text::TITLE)
                .font_weight(FontWeight::BOLD)
                .text_color(theme.bright)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(subtitle.to_string()),
        )
}

/// A tooltip that follows the cursor above everything else in the window.
///
/// It is a layer of the root view rather than a child of the treemap, so it is
/// never clipped at the edge of the mosaic, and it tracks the pointer the
/// hover logic already maintains, so it cannot lag behind the tile it
/// describes.
pub fn cursor_tooltip(
    app: &Disktree,
    window: &Window,
    cx: &gpui_kit::App,
) -> Option<Div> {
    // Placement is in pixels because the pointer is; the card's own size and
    // gaps come from the rem scale so they follow interface zoom.
    const HEIGHT_REMS: f32 = 6.5;
    let rem = window.rem_size().as_f32();
    let width = size::TOOLTIP.0 * rem;
    let height = HEIGHT_REMS * rem;
    let gap = space::MD.0 * rem;
    let edge = space::XS.0 * rem;

    let pointer = app.pointer?;
    let content = hover_tooltip(app, cx)?;
    let origin = app.treemap_origin.get();
    let window_size = window.bounds().size;

    // Flip to the other side of the pointer rather than overflow the window.
    let anchor_x = origin.x.as_f32() + pointer.x.as_f32();
    let anchor_y = origin.y.as_f32() + pointer.y.as_f32();
    let x = if anchor_x + gap + width > window_size.width.as_f32() {
        (anchor_x - gap - width).max(edge)
    } else {
        anchor_x + gap
    };
    let y = if anchor_y + gap + height > window_size.height.as_f32() {
        (anchor_y - gap - height).max(edge)
    } else {
        anchor_y + gap
    };

    Some(
        card_surface(cx)
            .absolute()
            .left(px(x))
            .top(px(y))
            .child(content),
    )
}

/// The same surface treatment as Omarchy's tooltip, square and bordered,
/// so an anchored surface of this app does not drift from the system's.
/// Translucent so the mosaic stays visible underneath it.
fn card_surface(cx: &gpui_kit::App) -> Div {
    let theme = cx.omarchy();
    div()
        .w(size::TOOLTIP)
        .flex()
        .flex_col()
        .gap(space::XS)
        .px(space::SM)
        .py(space::SM)
        .border_1()
        .border_color(theme.control_border())
        .bg(theme.background.opacity(0.93))
        .text_color(theme.foreground)
        .font_family(appearance::font(theme))
        .text_size(text::CAPTION)
}

/// The card under `<` or `>` while it is hovered: what hovering a tile
/// shows, for the directory the button goes to, so where it leads is known
/// before going. Drawn by the app rather than as a tooltip, which GPUI puts
/// at the pointer, over the button itself.
fn history_card(app: &Disktree, back: bool, cx: &gpui_kit::App) -> Div {
    let (label, keys) = if back {
        (
            tr("Back", "返回"),
            tr("alt \u{2190} \u{00b7} side button", "Alt + ← · 鼠标侧键"),
        )
    } else {
        (
            tr("Forward", "前进"),
            tr("alt \u{2192} \u{00b7} side button", "Alt + → · 鼠标侧键"),
        )
    };
    let card = app
        .history_target(back)
        .and_then(|(_, crumbs)| node_card(app, &crumbs, keys, cx));
    card_surface(cx)
        .debug_selector(|| "history-tip".into())
        .map(|surface| match card {
            Some(card) => surface.child(card),
            // Nowhere to go: the button is disabled; say what it is for.
            None => surface.child(format!("{label} \u{00b7} {keys}")),
        })
}

/// The tooltip content for the hovered tile: everything the tile cannot show.
pub fn hover_tooltip(app: &Disktree, cx: &gpui_kit::App) -> Option<Div> {
    let crumbs = app.hovered.as_deref()?;
    let is_dir = app.node_at(crumbs)?.is_dir();
    let keys = if is_dir {
        tr("space mark · enter open", "空格标记 · Enter 打开")
    } else {
        tr("space mark", "空格标记")
    };
    node_card(app, crumbs, keys, cx)
}

/// What is known about the node at `crumbs`, as a card: name, path, size and
/// share, counts, and badges, with `keys` for what can be done from there.
fn node_card(
    app: &Disktree,
    crumbs: &[usize],
    keys: &str,
    cx: &gpui_kit::App,
) -> Option<Div> {
    let theme = cx.omarchy();
    let node = app.node_at(crumbs)?;
    let path = app.path_at(crumbs);
    let parent = crumbs[..crumbs.len().saturating_sub(1)].to_vec();
    let parent_value = app.node_at(&parent).map_or(0, |node| node.bytes);
    let marked = path.as_deref().is_some_and(|path| app.marks.contains(path));
    let hidden = node.name.starts_with('.');
    let covered = marks_ancestor(app, path.as_deref());

    let mut tip =
        div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::XS)
                    .child(
                        gpui_omarchy::icon(if node.is_dir() {
                            gpui_omarchy::IconName::FolderOpen
                        } else {
                            gpui_omarchy::IconName::File
                        })
                        .size(icon::SM)
                        .text_color(theme.secondary),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.bright)
                            .child(node.name.to_string()),
                    ),
            )
            .child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(theme.secondary)
                    .child(path.as_deref().map_or_else(String::new, |path| {
                        app.display_path(path)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::SM)
                    .child(
                        div()
                            .text_size(text::TITLE)
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.bright)
                            .child(human_bytes(node.bytes)),
                    )
                    .child(widgets::glyph_bar(
                        node.bytes,
                        parent_value.max(1),
                        10,
                        theme.secondary,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(text::CAPTION)
                            .text_color(theme.secondary)
                            .child(widgets::percent(node.bytes, parent_value)),
                    ),
            )
            .child(
                div()
                    .text_size(text::CAPTION)
                    .text_color(theme.secondary)
                    .child(tr_format!(
                        "{} files · {} dirs · {} direct",
                        "{} 个文件 · {} 个目录 · 直接占用 {}",
                        widgets::human_count(node.files),
                        widgets::human_count(
                            u64::from(node.dirs)
                                .saturating_sub(u64::from(node.is_dir()))
                        ),
                        human_bytes(node.own_bytes())
                    )),
            );

    let mut badges = div().flex().flex_row().gap(space::XS).flex_wrap();
    match app.tile_freshness(crumbs) {
        treemap_view::TileFreshness::Fresh => {}
        treemap_view::TileFreshness::Stale => {
            badges = badges.child(widgets::chip(
                tr("Stale", "待更新"),
                theme.secondary,
                cx,
            ));
        }
        treemap_view::TileFreshness::Scheduled => {
            badges = badges.child(widgets::chip(
                tr("Queued for refresh", "正在等待刷新"),
                theme.secondary,
                cx,
            ));
        }
        treemap_view::TileFreshness::Updating => {
            badges = badges.child(widgets::chip(
                tr("Refreshing…", "正在刷新…"),
                theme.foreground,
                cx,
            ));
        }
    }
    if hidden {
        badges = badges.child(widgets::chip(
            tr("Hidden", "隐藏"),
            theme.secondary,
            cx,
        ));
    }
    if marked {
        badges = badges.child(widgets::chip(
            tr("Marked for removal", "已标记待清理"),
            theme.danger,
            cx,
        ));
    }
    if let Some(ancestor) = covered {
        badges = badges.child(widgets::chip(
            tr_format!(
                "Inside marked {ancestor}",
                "位于已标记的 {ancestor} 中"
            ),
            theme.secondary,
            cx,
        ));
    }
    tip = tip.child(badges);
    tip = tip.child(
        div()
            .text_size(text::CAPTION)
            .text_color(theme.secondary.opacity(0.7))
            .child(keys.to_string()),
    );
    Some(tip)
}

/// The modifier the help names for clicks and interface zoom. Both are
/// accepted everywhere; this is the one each platform's users reach for, and
/// on macOS ctrl-click is a right-click.
const MODIFIER_CLICK: &str = if cfg!(target_os = "macos") {
    "\u{2318}-click"
} else {
    "ctrl-click"
};
const MODIFIER_ZOOM: &str = if cfg!(target_os = "macos") {
    "\u{2318} = / - / 0"
} else {
    "ctrl = / - / 0"
};
const MODIFIER_OPEN: &str = if cfg!(target_os = "macos") {
    "\u{2318}O"
} else {
    "ctrl-o"
};

fn help_overlay(app: &Disktree, cx: &Context<'_, Disktree>) -> Stateful<Div> {
    let theme = cx.omarchy().clone();
    let close: fn(&mut Disktree, &mut Context<'_, Disktree>) = |this, cx| {
        this.show_help = false;
        cx.notify();
    };
    // Sentence case, and the tile a key acts on is always the one under the
    // pointer if the pointer moved last, else the keyboard selection.
    let rows = [
        (
            "space / x",
            tr(
                "Mark or unmark the tile you point at",
                "标记或取消标记鼠标指向的方块",
            ),
        ),
        (
            MODIFIER_CLICK,
            tr("Mark without moving the selection", "标记时保持当前选中项"),
        ),
        (
            "enter",
            tr(
                "Open that directory, at any depth",
                "打开该目录（不限层级）",
            ),
        ),
        (
            "\u{232b} / esc",
            tr("Go up one directory", "返回上一级目录"),
        ),
        (
            "alt \u{2190} / \u{2192}",
            tr(
                "Back or forward, as do the mouse's side buttons",
                "后退或前进，也可使用鼠标侧键",
            ),
        ),
        (
            "\u{2190} \u{2191} \u{2193} \u{2192}",
            tr("Move between tiles at this level", "在同一级的方块间移动"),
        ),
        (
            "tab",
            tr("Next largest sibling", "选择下一个较小的同级项目"),
        ),
        (
            "scroll",
            tr(
                "Zoom toward a directory, then go into it",
                "放大并进入指向的目录",
            ),
        ),
        (
            "shift-scroll",
            tr("Pan the magnified view", "平移放大后的视图"),
        ),
        (
            tr("[ / ]", "减少或增加同时显示的层数"),
            "Draw fewer or more levels at once",
        ),
        (
            tr("- / = / 0", "放大、缩小或重置视图"),
            "Magnify, shrink, or reset the view",
        ),
        (MODIFIER_ZOOM, tr("Interface zoom", "缩放界面")),
        (
            "/",
            tr(
                "Filter by name: only matches keep their colour; enter shows only them",
                "按名称筛选。匹配项保留颜色，按 Enter 仅显示匹配项",
            ),
        ),
        ("c", tr("Review the marked list", "复核标记清单")),
        (
            "t",
            tr(
                "Size, files or age: what areas and colours say",
                "切换大小、文件数或修改时间，改变面积和颜色的含义",
            ),
        ),
        (
            "r",
            tr("Scan again from the same root", "从当前根目录重新扫描"),
        ),
        ("esc", tr("Stop a scan in progress", "停止正在进行的扫描")),
        ("v", tr("Scan another volume", "扫描其他存储卷")),
        (
            MODIFIER_OPEN,
            tr("Choose another directory to scan", "选择其他目录来扫描"),
        ),
        (
            "g",
            tr(
                "The whole disk; click any directory above to widen",
                "扫描整块磁盘。点击上方父目录可扩大扫描范围",
            ),
        ),
        (
            "d",
            tr("Disk usage or apparent size", "切换实际占用和逻辑大小"),
        ),
        (
            "i",
            tr("Include or skip hidden entries", "显示或隐藏隐藏项目"),
        ),
        (
            "p",
            tr("Show or hide the selection line", "显示或隐藏选中项指示线"),
        ),
        (
            "o",
            if cfg!(target_os = "macos") {
                tr("Show it in Finder", "在访达中显示")
            } else if cfg!(windows) {
                tr("Show it in File Explorer", "在文件资源管理器中显示")
            } else {
                tr("Show it in the file manager", "在文件管理器中显示")
            },
        ),
        ("q", tr("Quit", "退出")),
        ("", ""),
        (
            tr("Review screen", "复核页面"),
            tr(
                "m trash \u{00b7} p permanent \u{00b7} ! unmark all \u{00b7} s save list \u{00b7} a copy as prompt",
                "m 移到回收站 · p 永久删除 · ! 取消全部标记 · s 保存清单 · a 复制为提示词",
            ),
        ),
        (
            tr("", "Enter 确认 · Esc 返回"),
            "enter commits \u{00b7} esc goes back",
        ),
        (
            tr("", "永久删除前始终需要确认"),
            "A permanent deletion always asks first",
        ),
    ];

    let mut keys = div().flex().flex_col().gap(space::SM);
    for (key, label) in rows {
        if key.is_empty() && label.is_empty() {
            continue;
        }
        keys = keys.child(
            div()
                .flex()
                .flex_row()
                .gap(space::MD)
                .items_center()
                .child(
                    div()
                        .w(size::KEY_LANE)
                        .flex_shrink_0()
                        .text_size(text::CAPTION)
                        .text_color(theme.accent)
                        .child(key.to_string()),
                )
                .child(
                    div()
                        .text_size(text::BODY)
                        .text_color(theme.foreground)
                        .child(label.to_string()),
                ),
        );
    }

    let card = div()
        .flex()
        .flex_col()
        .gap(space::MD)
        .w(size::HELP)
        .p(space::XL)
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface)
        .child(page_header(
            "help-close",
            gpui_omarchy::IconName::Keyboard,
            tr("Keyboard and mouse", "键盘和鼠标"),
            close,
            cx,
        ))
        .child(keys)
        .child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.secondary)
                .child(tr_format!(
                    "?, esc or a click outside closes \u{00b7} {} \u{00b7} {}",
                    "按 ?、Esc 或点击外部关闭 · {} · {}",
                    app.root_path.display(),
                    app.options.metric.label()
                )),
        );
    modal("help", &theme, card, close, cx)
}
