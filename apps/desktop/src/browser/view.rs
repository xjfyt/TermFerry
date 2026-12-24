use super::*;

fn tool(id: &'static str, symbol: I, label: &'static str) -> Stateful<Div> {
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .size(px(31.))
        .flex_shrink_0()
        .rounded(px(9.))
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(rgb(RAISED)))
        .active(|s| s.bg(rgb(0x32496c)).relative().top(px(1.)).opacity(0.82))
        .tooltip(chrome::tip(label))
        .child(glyph(symbol, 17., TEXT))
}

impl Desktop {
    pub(crate) fn browser_view(&self, id: usize, cx: &Cx) -> Div {
        let Some(b) = self.browsers.iter().find(|b| b.id == id) else {
            return col();
        };
        let current = self.records.iter().find_map(|r| match &r.data {
            Data::Host(h) if r.id == b.host => Some(h),
            _ => None,
        });
        let host = current
            .map(Host::display_name)
            .unwrap_or_else(|| self.t("选择主机", "Select host"))
            .to_owned();
        let picker = row()
            .id("browser-peer")
            .role(Role::Button)
            .aria_label(host.clone())
            .px_2()
            .h(px(34.))
            .max_w(px(188.))
            .rounded(px(9.))
            .cursor_pointer()
            .bg(rgb(if b.picking { 0x32496c } else { RAISED }))
            .hover(|s| s.bg(rgb(0x474b59)))
            .child(termferry_icons::badge(
                &current.map(|h| self.os_for(h)).unwrap_or_default(),
                23.,
            ))
            .child(div().min_w_0().truncate().child(host))
            .child(glyph(I::ChevronDown, 13., TEXT))
            .on_click(cx.listener(move |s, _, w, cx| {
                if let Some(b) = s.browsers.iter_mut().find(|b| b.id == id) {
                    b.picking = !b.picking || b.host.is_empty();
                    if b.picking {
                        b.filter.update(cx, |f, cx| {
                            f.set_value("", w, cx);
                            f.focus(w, cx)
                        })
                    }
                    cx.notify();
                }
            }));
        let mut bar = row()
            .relative()
            .h(px(BAR))
            .flex_shrink_0()
            .px_3()
            .bg(rgb(SIDE))
            .gap_1()
            .child(picker);
        let live = b.link.is_some();
        if live && !b.external && !b.failed && EMBEDDED {
            for (key, icon, label) in [
                ("back", I::ArrowLeft, self.t("后退", "Back")),
                ("next", I::ArrowRight, self.t("前进", "Forward")),
                ("reload", I::RefreshCw, self.t("刷新", "Reload")),
            ] {
                if (key == "back" && !b.history.0) || (key == "next" && !b.history.1) {
                    bar = bar.child(
                        row()
                            .justify_center()
                            .size(px(31.))
                            .flex_shrink_0()
                            .opacity(0.34)
                            .child(glyph(icon, 17., MUTED)),
                    );
                    continue;
                }
                bar = bar.child(tool(key, icon, label).on_click(cx.listener(
                    move |s, _, w, cx| {
                        if let Some(b) = s.browsers.iter_mut().find(|b| b.id == id) {
                            b.picking = false;
                            b.notice = None;
                            w.focus(&s.root, cx);
                            b.navigate(match key {
                                "back" => Navigation::Back,
                                "next" => Navigation::Forward,
                                _ => Navigation::Refresh,
                            });
                            cx.notify();
                        }
                    },
                )));
            }
        }
        bar = bar.child(
            div()
                .min_w_0()
                .flex_1()
                .mx_1()
                .bg(rgb(BG))
                .rounded(px(10.))
                .child(
                    Input::new(&b.address)
                        .aria_label(self.t("服务地址", "Service URL"))
                        .appearance(false)
                        .cleanable(true)
                        .prefix(glyph(
                            if b.location.as_ref().is_some_and(|url| {
                                url.scheme() == "https"
                                    && url.as_str() == b.address.read(cx).value().as_ref()
                            }) {
                                I::Lock
                            } else {
                                I::Globe
                            },
                            16.,
                            MUTED,
                        )),
                ),
        );
        if current.is_some() {
            let saved = b.favorites(&self.store);
            let marked =
                favorite(&b.address.read(cx).value()).is_some_and(|url| saved.contains(&url));
            bar = bar.child(
                tool(
                    "favorite",
                    if marked {
                        I::BookmarkCheck
                    } else {
                        I::Bookmark
                    },
                    if marked {
                        self.t("移除收藏", "Remove bookmark")
                    } else {
                        self.t("收藏此路径", "Bookmark path")
                    },
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(b) = s.browsers.iter_mut().find(|b| b.id == id) {
                        b.toggle_favorite(&s.store, s.prefs.zh, cx)
                    }
                })),
            );
        }
        bar = bar.child(
            button(
                "open-site",
                I::ArrowRight,
                if EMBEDDED {
                    self.t("打开", "Open")
                } else {
                    self.t("用系统浏览器打开", "Open in system browser")
                },
            )
            .bg(rgb(0x32496c))
            .on_click(cx.listener(move |s, _, w, cx| s.browse(id, false, w, cx))),
        );
        if live {
            bar = bar
                .when(!b.link.as_ref().is_some_and(|l| l.proxy), |bar| {
                    bar.child(
                        tool(
                            "external",
                            I::ExternalLink,
                            self.t("用系统浏览器打开", "Open in system browser"),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| s.browse(id, true, w, cx))),
                    )
                })
                .child(
                    tool(
                        "stop-site",
                        I::Square,
                        self.t("断开隧道", "Disconnect tunnel"),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(b) = s.browsers.iter_mut().find(|b| b.id == id) {
                            b.stop();
                            b.notice = None;
                            w.focus(&s.root, cx);
                            cx.notify();
                        }
                    })),
                );
        }
        bar = bar.child(
            tool(
                "new-browser",
                I::Plus,
                self.t("新建浏览器标签", "New browser tab"),
            )
            .on_click(cx.listener(|s, _, w, cx| s.new_browser(None, w, cx))),
        );
        if b.loading && !b.picking && !b.failed {
            // Keep animation inside GPUI chrome. Native page bounds do not
            // move when loading starts or finishes.
            bar = bar.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .w_full()
                    .h(px(3.))
                    .overflow_hidden()
                    .bg(rgb(0x303951))
                    .child(
                        div()
                            .absolute()
                            .h_full()
                            .w(relative(0.3))
                            .rounded_full()
                            .bg(rgb(0x60b9ff))
                            .with_animation(
                                ("browser-loading", id),
                                Animation::new(Duration::from_millis(1150))
                                    .repeat_synced()
                                    .with_max_fps(30.),
                                |el, t| el.left(relative(1.3 * t - 0.3)),
                            ),
                    ),
            );
        }
        let mut status = row()
            .h(px(STATUS))
            .px_4()
            .bg(rgb(SIDE))
            .flex_shrink_0()
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .child(
                div()
                    .size(px(7.))
                    .rounded_full()
                    .bg(rgb(if live { MINT } else { MUTED })),
            );
        if let Some(link) = &b.link {
            status = status
                .child(div().text_color(rgb(MINT)).child(if link.proxy {
                    self.t("SSH · 远端网络", "SSH · Remote network")
                } else {
                    self.t("SSH · 端口转发", "SSH · Port forward")
                }))
                .child(
                    div().min_w_0().truncate().child(
                        current
                            .map(Host::display_name)
                            .unwrap_or_default()
                            .to_owned(),
                    ),
                );
        } else {
            status = status.child(self.t("尚未连接", "Disconnected"));
        }
        if let Some(target) = &b.popup {
            status = status
                .child(div().flex_1())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(TEXT))
                        .child(format!(
                            "{}  {}",
                            self.t("新窗口", "New window"),
                            target.origin().ascii_serialization()
                        )),
                )
                .child(
                    row()
                        .id("continue-popup")
                        .cursor_pointer()
                        .text_color(rgb(ACCENT))
                        .hover(|s| s.underline())
                        .child(self.t("在此标签打开", "Open here"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(b) = s.browsers.iter_mut().find(|b| b.id == id)
                                && let Some(url) = b.popup.take()
                            {
                                w.focus(&s.root, cx);
                                b.notice = None;
                                b.navigate(Navigation::Load(url));
                                cx.notify();
                            }
                        })),
                )
                .child(
                    tool("dismiss-popup", I::X, self.t("忽略", "Dismiss")).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(b) = s.browsers.iter_mut().find(|b| b.id == id) {
                                b.popup = None;
                                cx.notify();
                            }
                        },
                    )),
                );
        } else if let Some(notice) = b.notice {
            status = status.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(AMBER))
                    .child(notice),
            );
        } else if b.loading {
            status = status.child(div().flex_1()).child(
                div()
                    .text_color(rgb(ACCENT))
                    .child(self.t("正在加载…", "Loading…")),
            );
        } else if let Some(link) = &b.link {
            status = status
                .child(div().flex_1())
                .child(link.tunnel.addr().to_string());
        }
        let mut root = col().size_full().child(bar);
        if b.picking {
            root = root.child(self.browser_hosts(Some(b), &b.filter, cx).with_animation(
                ("browser-picker", id),
                enter(185),
                |el, t| el.relative().top(px((1. - t) * 9.)).opacity(t),
            ));
        } else if b.failed {
            root = root.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(row().justify_center().size(px(54.)).rounded(px(16.)).bg(rgb(0x403542)).child(glyph(I::CircleAlert, 26., AMBER)))
                    .child(div().text_color(rgb(MUTED)).child(b.link.as_ref().map(|l|l.remote.origin().ascii_serialization()).unwrap_or_default()))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(18.))
                            .child(self.t("网页加载失败", "Could not load page")),
                    )
                    .child(div().text_color(rgb(MUTED)).child(if b.link.as_ref().is_some_and(|l|l.proxy){
                        self.t("请检查远端主机能否解析并访问此网站，以及证书是否有效。","Check DNS, network access from the SSH host and the site certificate.")
                    }else{self.t("请检查远端服务是否启动、监听端口和证书是否正确。","Check the remote service, listening port and certificate.")}))
                    .child(
                        row().gap_3()
                        .child(button("edit-site", I::Globe, self.t("修改地址", "Edit address"))
                            .on_click(cx.listener(move |s,_,w,cx|{s.browser_key(id,"l",true,w,cx);})))
                        .child(button("retry-site", I::RefreshCw, self.t("重新加载", "Try again"))
                            .bg(rgb(0x2267b4))
                            .on_click(cx.listener(move |s, _, w, cx| s.browse(id, false, w, cx)))),
                    ).with_animation(("browser-failed",id),enter(200),|el,t|el.relative().top(px((1.-t)*10.)).opacity(t)),
            );
        } else if !live || b.external || !EMBEDDED {
            let mut body = col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(
                    row()
                        .size(px(60.))
                        .justify_center()
                        .bg(rgb(SIDE))
                        .rounded(px(17.))
                        .child(glyph(I::Globe, 29., ACCENT))
                        .with_animation(("site-globe", id), enter(320), |el, t| {
                            el.relative().top(px(10. * (1. - t))).opacity(t)
                        }),
                )
                .child(
                    div()
                        .text_size(px(19.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.t("浏览器", "Browser")),
                )
                .child(div().text_color(rgb(MUTED)).child(if live {
                    self.t(
                        "保持此标签打开，系统浏览器即可通过 SSH 访问服务。",
                        "Keep this tab open while using your system browser.",
                    )
                } else {
                    self.t(
                        "输入端口访问远端服务，或输入域名通过这台主机浏览网站。",
                        "Enter a service port or browse a website through this SSH host.",
                    )
                }));
            if !live {
                let mut examples = row().gap_2().mt_2();
                for (index, (icon, label, sample)) in [
                    (I::Server, self.t("远端端口", "Remote port"), "8080"),
                    (I::Globe, self.t("网站", "Website"), "https://example.org"),
                ]
                .into_iter()
                .enumerate()
                {
                    examples = examples.child(
                        row()
                            .id(("site-example", index))
                            .role(Role::Button)
                            .aria_label(format!("{label} {sample}"))
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .rounded(px(10.))
                            .bg(rgb(SIDE))
                            .hover(|s| s.bg(rgb(RAISED)))
                            .active(|s| s.relative().top(px(1.)))
                            .text_size(px(13.))
                            .child(glyph(icon, 15., ACCENT))
                            .child(label)
                            .child(div().text_color(rgb(MUTED)).child(sample))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if let Some(b) = s.browsers.iter_mut().find(|b| b.id == id) {
                                    b.notice = None;
                                    b.set_address(sample, w, cx);
                                    b.address.update(cx, |a, cx| {
                                        a.focus(w, cx);
                                        a.select_all(w, cx)
                                    });
                                    cx.notify();
                                }
                            })),
                    );
                }
                body = body.child(examples);
            }
            if live {
                body = body.child(
                    button(
                        "open-external",
                        I::ExternalLink,
                        self.t("用系统浏览器打开", "Open in system browser"),
                    )
                    .bg(rgb(RAISED))
                    .on_click(cx.listener(move |s, _, w, cx| s.browse(id, true, w, cx))),
                );
            } else {
                let mut links = col()
                    .max_h(px(228.))
                    .w(px(460.))
                    .id("bookmarks")
                    .overflow_y_scroll()
                    .gap_1();
                for (index, url) in b.favorites(&self.store).into_iter().enumerate() {
                    links = links.child(
                        row()
                            .id(("bookmark", index))
                            .flex_shrink_0()
                            .rounded(px(10.))
                            .p_3()
                            .bg(rgb(SIDE))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(RAISED)))
                            .child(glyph(I::Bookmark, 15., ACCENT))
                            .child(div().flex_1().truncate().child(url.clone()))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if let Some(b) = s.browsers.iter().find(|b| b.id == id) {
                                    b.set_address(&url, w, cx);
                                }
                                s.browse(id, false, w, cx)
                            })),
                    );
                }
                body = body.child(links);
            }
            root = root.child(
                body.with_animation(("browser-start", id), enter(215), |el, t| {
                    el.relative().top(px((1. - t) * 12.)).opacity(t)
                }),
            );
        } else {
            root = root.child(div().flex_1());
        }
        root.child(status)
    }

    pub(crate) fn browser_hosts(&self, tab: Option<&Tab>, filter: &Field, cx: &Cx) -> Div {
        let id = tab.map(|b| b.id);
        let query = filter.read(cx).value().trim().to_lowercase();
        let groups: HashMap<_, _> = self
            .records
            .iter()
            .filter_map(|r| match &r.data {
                Data::Group(g) => Some((&r.id, g.label.as_str())),
                _ => None,
            })
            .collect();
        let mut hosts: Vec<_> = self
            .records
            .iter()
            .filter_map(|r| {
                let Data::Host(h) = &r.data else { return None };
                let group = h
                    .group_id
                    .as_ref()
                    .and_then(|k| groups.get(k))
                    .copied()
                    .unwrap_or(self.t("未分组", "Ungrouped"));
                let user = if h.username.is_empty() {
                    String::new()
                } else {
                    format!("{}@", h.username)
                };
                let detail = format!("{user}{}:{}  ·  {group}", h.host, h.port);
                (query.is_empty()
                    || [h.display_name(), &detail]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&query)))
                .then_some((&r.id, h, detail))
            })
            .collect();
        hosts.sort_by_cached_key(|(_, h, _)| h.display_name().to_lowercase());
        let mut rows = col()
            .id(("site-hosts", id.unwrap_or_default()))
            .flex_1()
            .overflow_y_scroll()
            .gap_2()
            .pb_5();
        if hosts.is_empty() {
            rows = rows.child(div().p_4().text_color(rgb(MUTED)).child(self.t(
                "未找到主机，请检查搜索条件或先添加主机。",
                "No matches. Clear the search or add a host first.",
            )));
        }
        for (key, h, detail) in hosts {
            let selected = tab.is_some_and(|b| *key == b.host);
            let key = key.clone();
            rows = rows.child(
                row()
                    .id(format!("site-{key}"))
                    .role(Role::Button)
                    .aria_label(h.display_name().to_owned())
                    .flex_shrink_0()
                    .px_3()
                    .h(px(60.))
                    .gap_3()
                    .rounded(px(13.))
                    .cursor_pointer()
                    .bg(rgb(SIDE))
                    .hover(|s| s.bg(rgb(RAISED)))
                    .active(|s| s.bg(rgb(0x32496c)).relative().top(px(1.)))
                    .child(termferry_icons::badge(&self.os_for(h), 36.))
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(div().truncate().child(h.display_name().to_owned()))
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(MUTED))
                                    .text_size(px(12.))
                                    .child(detail),
                            ),
                    )
                    .child(glyph(
                        if selected { I::Check } else { I::ChevronRight },
                        16.,
                        if selected { ACCENT } else { MUTED },
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let b = if let Some(id) = id {
                            s.browsers.iter_mut().find(|b| b.id == id)
                        } else {
                            s.new_browser(None, w, cx);
                            s.browsers.last_mut()
                        };
                        if let Some(b) = b {
                            if b.host != key {
                                b.stop();
                                if !b.host.is_empty() {
                                    b.set_address("", w, cx);
                                }
                                b.host = key.clone();
                            }
                            b.picking = false;
                            b.notice = None;
                            b.address.update(cx, |a, cx| {
                                a.focus(w, cx);
                                a.select_all(w, cx)
                            });
                            cx.notify();
                        }
                    })),
            );
        }
        col().flex_1().min_w_0().bg(rgb(BG)).rounded_tl(px(16.)).items_center().child(
            col()
                .flex_1()
                .w_full()
                .max_w(px(720.))
                .px_6()
                .pt_6()
                .gap_3()
                .child(row().gap_3()
                    .child(row().size(px(42.)).rounded(px(13.)).bg(rgb(0x124b71)).justify_center().child(glyph(I::Globe,22.,TEXT)))
                    .child(col().gap_1().child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD)
                        .child(if tab.is_none(){self.t("浏览器","Browser")}else{self.t("选择 SSH 主机","Select SSH host")}))
                    .child(div().text_size(px(13.)).text_color(rgb(MUTED)).child(
                        self.t("选择主机，再输入端口或网址。连接仅在打开网页时建立。","Select a host, then enter a port or URL. SSH connects when you open the page.")))))

                .child(
                    Input::new(filter)
                        .cleanable(true)
                        .prefix(glyph(I::Search, 16., MUTED)),
                )
                .child(rows),
        )
    }
}
