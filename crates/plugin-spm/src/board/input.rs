//! User input, chrome commands, and panel event handling for the board.

use super::*;

impl BoardPanel {
    pub(super) fn invoke(&mut self, target: Target, now: Instant) -> Result<PanelUpdate> {
        let lang = self.lang();
        match target {
            Target::Zoom(zoom) => self.zoom = zoom,
            Target::Event(id, evidence) => {
                self.preview_event = Some((id.clone(), evidence.clone()));
                self.select(id, self.detail_open, now)?;
                self.selected_evidence = Some(evidence);
                self.request_evidence(now, false)?;
            }
            Target::OpenEvidence => {
                self.evidence_open = true;
                self.detail_open = true;
                self.request_evidence(now, false)?;
            }
            Target::ShowOnBoard => {
                self.reveal_after_layout = true;
                self.view = BoardView::Board;
                self.detail_open = false;
                self.evidence_open = false;
                self.scroll = 0.0;
                self.filter = Filter::default();
                self.done_open = true;
                self.collapsed.clear();
                if let (Some(board), Some(id)) = (&self.board, &self.selected) {
                    if let Some(card) = model::find(board, id) {
                        self.tab = DisplayColumn::of(card.stage.stage);
                    }
                }
            }
            Target::View(view) => {
                self.preview_event = None;
                self.view = view;
                self.evidence_open = false;
                self.scroll = 0.0;
                self.detail_open = false;
            }
            Target::Refresh => self.refresh(now)?,
            Target::CopySummary => {
                if let Some(board) = &self.board {
                    let request = Request::BuildBriefing(BuildBriefingRequest {
                        project_id: board.project_id.clone(),
                        delivery_scope_id: board.delivery_scope_id.clone(),
                        revision: board.revision,
                        locale: if lang.zh { "zh-CN" } else { "en" }.into(),
                        timezone: board.project_timezone.clone(),
                    });
                    let revision = board.revision;
                    self.send(request, Pending::Briefing(revision), now)?;
                }
            }
            Target::RestartDemo | Target::RetryLoad => {
                self.status = None;
                match &mut self.backend {
                    Backend::Demo(demo) => demo.restart(now),
                    Backend::Host => {
                        let _ = self.ctx.ipc.with(|ipc| ipc.cancel(self.subscription));
                        let query = ProjectQuery {
                            project_id: self.config.project_id.clone(),
                            delivery_scope_id: self.config.delivery_scope_id.clone(),
                            view: ViewKind::Board,
                            filter: None,
                            detail_level: DetailLevel::Standard,
                            sort: Vec::new(),
                        };
                        let payload = serde_json::to_vec(&query)
                            .map_err(|e| Error::Invalid(e.to_string()))?;
                        self.subscription = self.ctx.ipc.with(|ipc| {
                            ipc.subscribe(
                                &self.ctx.scope,
                                Query {
                                    endpoint: "spm.v2/read-model".into(),
                                    payload: Arc::from(payload),
                                },
                            )
                        })?;
                        self.started = now;
                        self.load_error = None;
                    }
                }
            }
            Target::Model(model) => {
                self.filter.model = model;
                self.scroll = 0.0;
            }
            Target::CycleModel => {
                let models: Vec<String> = self
                    .board
                    .iter()
                    .flat_map(|b| b.lanes.iter().filter_map(|l| l.swimlane.model.clone()))
                    .collect();
                let next = match &self.filter.model {
                    None => models.first().cloned(),
                    Some(m) => models
                        .iter()
                        .position(|x| x == m)
                        .and_then(|i| models.get(i + 1))
                        .cloned(),
                };
                self.filter.model = next;
                self.scroll = 0.0;
            }
            Target::Attention => {
                self.filter.attention = !self.filter.attention;
                self.scroll = 0.0;
            }
            Target::Find => {
                let style = self.find_bounds.map(|bounds| {
                    let mut style = TextInputStyle::new(
                        RectDip {
                            w: bounds.w.max(260.0),
                            ..bounds
                        },
                        self.palette.primary,
                        self.palette.card,
                        13.0,
                    );
                    style.padding = [10.0, 0.0, 10.0, 0.0];
                    style.radius = bounds.h / 2.0;
                    style.accent = Some(self.palette.accent);
                    style.placeholder = Some(lang.t("Number, title or person"));
                    style
                });
                return Ok(PanelUpdate {
                    commands: vec![HostCommand::RequestTextInput {
                        action: ACTION_FIND_TEXT,
                        initial: self.filter.query.clone().unwrap_or_default(),
                        multiline: false,
                        style,
                    }],
                    relayout: false,
                });
            }
            Target::ClearQuery => self.filter.query = None,
            Target::ClearFilters => {
                self.filter = Filter::default();
                self.scroll = 0.0;
            }
            Target::Select(id) => {
                let reopen = self.selected.as_ref() == Some(&id) && self.detail_open;
                if reopen {
                    // A second click on the open card closes the detail.
                    self.detail_open = false;
                } else {
                    self.select(id, true, now)?;
                }
            }
            Target::CloseDetail => {
                self.detail_open = false;
                self.evidence_open = false;
            }
            Target::ToggleLane(lane) => match self.collapsed.iter().position(|l| *l == lane) {
                Some(i) => {
                    self.collapsed.remove(i);
                }
                None => self.collapsed.push(lane),
            },
            Target::Tab(column) => {
                self.tab = column;
                self.scroll = 0.0;
            }
            Target::ToggleDone => self.done_open = !self.done_open,
            Target::OpenCi => {
                let intent = crate::ci_watch::entry::OpenIntent {
                    focus: crate::ci_watch::entry::Summary::from_snapshot(&self.ci).focus,
                    edit: None,
                };
                self.outbox.push(HostCommand::AppEvent {
                    topic: "ci.open".into(),
                    json: serde_json::to_string(&intent)
                        .map_err(|e| Error::Invalid(e.to_string()))?,
                });
            }
            Target::TrackCi(source) => self.track_ci(source, now)?,
            Target::OpenSource(source) => {
                if let Some(board) = &self.board {
                    let revision = board.revision;
                    self.send(
                        Request::ResolveNavigation(ResolveNavigationRequest {
                            source: source.clone(),
                            revision,
                        }),
                        Pending::Navigate(source),
                        now,
                    )?;
                }
            }
            Target::Copy(text) => {
                let written = self
                    .ctx
                    .clipboard
                    .as_ref()
                    .ok_or_else(|| Error::Backend("clipboard unavailable".into()))
                    .and_then(|c| c.with(|c| c.write_text(&self.ctx.scope, text.clone())));
                match written {
                    Ok(_) => self.say(lang.f("Copied {}", &[&text]), Some(Tone::Info)),
                    Err(error) => self.say(error.to_string(), Some(Tone::Danger)),
                }
            }
            Target::SelectEvidence(id) => {
                self.selected_evidence = if self.selected_evidence.as_ref() == Some(&id) {
                    None
                } else {
                    Some(id)
                };
            }
            Target::RetryEvidence => self.request_evidence(now, true)?,
        }
        Ok(self.redraw())
    }

    pub(super) fn key(&mut self, key: PanelKey, now: Instant) -> Result<PanelUpdate> {
        let nav = self.last.nav.clone();
        let current = self
            .selected
            .as_ref()
            .and_then(|id| nav.iter().position(|n| &n.id == id));
        let in_column = |column: usize| -> Vec<&NavCard> {
            let mut cards: Vec<&NavCard> = nav.iter().filter(|n| n.column == column).collect();
            cards.sort_by(|a, b| a.y.total_cmp(&b.y));
            cards
        };
        let page = self.last.board.map_or(300.0, |r| r.h * 0.9);
        let detail_mode = matches!(self.last.mode, Mode::Detail | Mode::CompactDetail);
        let target: Option<RecordId> = match key {
            PanelKey::Refresh => {
                self.refresh(now)?;
                None
            }
            PanelKey::Escape => {
                self.preview_event = None;
                if self.detail_open {
                    self.detail_open = false;
                    self.evidence_open = false;
                } else if self.selected.is_some() {
                    self.selected = None;
                } else {
                    return Ok(PanelUpdate::default());
                }
                None
            }
            PanelKey::Enter => {
                if let Some(id) = self.selected.clone() {
                    self.select(id, true, now)?;
                }
                None
            }
            PanelKey::PageUp | PanelKey::PageDown
                if detail_mode
                    || (self.detail_open && self.last.detail.is_some() && current.is_none()) =>
            {
                let delta = if key == PanelKey::PageUp { -page } else { page };
                self.detail_scroll = (self.detail_scroll + delta).max(0.0);
                None
            }
            PanelKey::PageUp | PanelKey::PageDown => {
                let delta = if key == PanelKey::PageUp { -page } else { page };
                self.scroll = (self.scroll + delta).max(0.0);
                None
            }
            PanelKey::Up | PanelKey::Down if detail_mode => {
                let delta = if key == PanelKey::Up { -48.0 } else { 48.0 };
                self.detail_scroll = (self.detail_scroll + delta).max(0.0);
                None
            }
            _ if nav.is_empty() => None,
            _ => match current {
                None => Some(nav[0].id.clone()),
                Some(index) => {
                    let me = &nav[index];
                    let column = in_column(me.column);
                    let at = column.iter().position(|n| n.id == me.id).unwrap_or(0);
                    match key {
                        PanelKey::Left | PanelKey::Right if self.view == BoardView::Timeline => {
                            let next = if key == PanelKey::Left {
                                index.checked_sub(1)
                            } else {
                                Some(index + 1)
                            };
                            next.and_then(|i| nav.get(i)).map(|n| n.id.clone())
                        }
                        PanelKey::Up => column.get(at.wrapping_sub(1)).map(|n| n.id.clone()),
                        PanelKey::Down => column.get(at + 1).map(|n| n.id.clone()),
                        PanelKey::Home => column.first().map(|n| n.id.clone()),
                        PanelKey::End => column.last().map(|n| n.id.clone()),
                        PanelKey::Left | PanelKey::Right if self.last.mode == Mode::Tabs => {
                            let tabs = &self.last.tabs;
                            let i = tabs.iter().position(|c| *c == self.tab).unwrap_or(0);
                            let next = if key == PanelKey::Left {
                                i.checked_sub(1)
                            } else {
                                Some(i + 1)
                            };
                            if let Some(column) = next.and_then(|i| tabs.get(i)) {
                                self.tab = *column;
                                self.scroll = 0.0;
                                self.selected = None;
                            }
                            None
                        }
                        PanelKey::Left | PanelKey::Right => {
                            let step: isize = if key == PanelKey::Left { -1 } else { 1 };
                            let columns = nav.iter().map(|n| n.column).max().unwrap_or(0) as isize;
                            let mut c = me.column as isize + step;
                            let mut found = None;
                            while (0..=columns).contains(&c) && found.is_none() {
                                let candidates = in_column(c as usize);
                                let centre = me.y + me.h / 2.0;
                                let distance = |n: &&NavCard| {
                                    (n.y + n.h / 2.0 - centre).abs()
                                        + if n.lane == me.lane { 0.0 } else { 10_000.0 }
                                };
                                found = candidates
                                    .iter()
                                    .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                                    .map(|n| n.id.clone());
                                c += step;
                            }
                            found
                        }
                        _ => None,
                    }
                }
            },
        };
        if let Some(id) = target {
            let open = self.detail_open;
            self.select(id, open, now)?;
        }
        Ok(self.redraw())
    }

    pub(super) fn scroll_by(&mut self, x: f32, y: f32, lines: f32) -> PanelUpdate {
        let delta = lines * 16.0;
        let in_detail = self.last.detail.is_some_and(|r| r.contains(x, y));
        if in_detail || matches!(self.last.mode, Mode::Detail | Mode::CompactDetail) {
            self.detail_scroll = (self.detail_scroll + delta).max(0.0);
        } else {
            self.scroll = (self.scroll + delta).max(0.0);
        }
        self.redraw()
    }

    /// Event handling with an explicit clock (tests drive the demo with it).
    /// The board's header as data: the host draws it in the fence title strip or a
    /// window title bar, and the board draws only its content.
    pub fn chrome(&self) -> PanelChrome {
        let lang = self.lang();
        let (project, scope) = match &self.board {
            Some(board) => (&board.project_id, &board.delivery_scope_id),
            None => (&self.config.project_id, &self.config.delivery_scope_id),
        };
        let demo = match &self.backend {
            Backend::Demo(demo) => Some(demo.step()),
            Backend::Host => None,
        };
        let subtitle = demo.map_or_else(String::new, |step| {
            format!(
                "{} · {} · {}",
                lang.t("Demo data"),
                lang.f(
                    "Step {} of {}",
                    &[&(step + 1).to_string(), &demo::step_count().to_string()]
                ),
                demo::STEP_NOTES[step]
            )
        });
        let refreshing = self.refreshing();
        let degraded = self
            .board
            .as_ref()
            .map(model::degraded_sources)
            .unwrap_or_default();
        let status = if refreshing {
            Some(ChromeStatus {
                text: lang.t("Refreshing…").to_owned(),
                severity: ChromeSeverity::Informational,
            })
        } else {
            degraded.first().map(|system| ChromeStatus {
                text: lang.f("{} did not refresh", &[model::system_label(*system)]),
                severity: ChromeSeverity::Warning,
            })
        };
        let mut commands = vec![
            ChromeCommand {
                id: CHROME_REFRESH,
                label: lang.t("Refresh").to_owned(),
                glyph: '\u{E72C}',
                enabled: !refreshing,
            },
            ChromeCommand {
                id: CHROME_COPY,
                label: lang.t("Copy summary").to_owned(),
                glyph: '\u{E8C8}',
                enabled: self.board.is_some(),
            },
        ];
        if demo.is_some() {
            commands.push(ChromeCommand {
                id: CHROME_RESTART_DEMO,
                label: lang.t("Restart demo").to_owned(),
                glyph: '\u{E777}',
                enabled: true,
            });
        }
        PanelChrome {
            title: format!("{project} · {scope}"),
            subtitle,
            status,
            commands,
            surface: self.palette.ground,
        }
    }

    pub fn handle(&mut self, event: PanelEvent, now: Instant) -> Result<PanelUpdate> {
        let mut update = self.handle_event(event, now)?;
        let chrome = self.chrome();
        if self.published_chrome.as_ref() != Some(&chrome) {
            self.published_chrome = Some(chrome.clone());
            update.merge(PanelUpdate {
                commands: vec![HostCommand::SetChrome(chrome)],
                relayout: false,
            });
        }
        update.commands.append(&mut self.outbox);
        Ok(update)
    }

    pub(super) fn handle_event(&mut self, event: PanelEvent, now: Instant) -> Result<PanelUpdate> {
        if self.stopped {
            return Err(Error::Closed);
        }
        match event {
            PanelEvent::Context { topic, .. } if topic == "board.timeline" => {
                self.view = BoardView::Timeline;
                Ok(self.redraw())
            }
            PanelEvent::Context { topic, json } if topic == "ci.snapshot" => {
                // A snapshot the monitor already validated; a bad one keeps the previous view.
                if let Ok(snapshot) = serde_json::from_str::<spm_contracts::CiWatchSnapshot>(&json)
                    && snapshot.validate().is_ok()
                {
                    self.ci = snapshot;
                    return Ok(self.redraw());
                }
                Ok(PanelUpdate::default())
            }
            PanelEvent::Inspect {
                action,
                layout_revision,
            } => {
                if layout_revision != self.layout_revision
                    || self.prepared_view_revision != self.view_revision
                {
                    return Ok(PanelUpdate::default());
                }
                let target = action
                    .and_then(|a| a.checked_sub(ACTION_BASE))
                    .and_then(|a| self.targets.get(a as usize));
                let preview = match target {
                    Some(Target::Event(id, e)) => Some((id.clone(), e.clone())),
                    _ => None,
                };
                if preview == self.preview_event {
                    return Ok(PanelUpdate::default());
                }
                self.preview_event = preview;
                if let Some((id, _)) = self.preview_event.clone() {
                    self.request_card_evidence(&id, now, false)?;
                }
                Ok(self.redraw())
            }
            PanelEvent::Command { id } => {
                let target = match id {
                    CHROME_REFRESH => Target::Refresh,
                    CHROME_COPY => Target::CopySummary,
                    CHROME_RESTART_DEMO => Target::RestartDemo,
                    _ => return Ok(PanelUpdate::default()),
                };
                self.invoke(target, now)
            }
            PanelEvent::Wake => {
                let mut update = self.deliver_demo(now)?;
                if matches!(self.backend, Backend::Host)
                    && self.board.is_none()
                    && now.duration_since(self.started) >= LIVE_WAIT
                {
                    update.merge(self.redraw());
                }
                Ok(update)
            }
            PanelEvent::Snapshot {
                subscription,
                bytes,
            } if subscription == self.subscription => {
                match self.handle_envelope(&bytes, now) {
                    Ok(update) => Ok(update),
                    Err(error) => {
                        // A rejected revision keeps the last good board.
                        if self.board.is_none() {
                            self.load_error = Some(error.to_string());
                        }
                        Ok(self.redraw())
                    }
                }
            }
            PanelEvent::Completion { operation, result } => {
                let Some(pending) = self.pending.remove(&operation) else {
                    return Ok(PanelUpdate::default());
                };
                self.handle_completion(pending, result)?;
                Ok(self.redraw())
            }
            PanelEvent::Invoke {
                action,
                layout_revision,
            } => {
                if layout_revision != self.layout_revision
                    || self.prepared_view_revision != self.view_revision
                {
                    return Ok(PanelUpdate::default());
                }
                let Some(target) = action
                    .checked_sub(ACTION_BASE)
                    .and_then(|i| self.targets.get(i as usize))
                    .cloned()
                else {
                    return Ok(PanelUpdate::default());
                };
                self.invoke(target, now)
            }
            PanelEvent::TextSubmitted {
                action: ACTION_FIND_TEXT,
                text,
            } => {
                let text = text.trim();
                self.filter.query = (!text.is_empty()).then(|| text.to_owned());
                self.scroll = 0.0;
                Ok(self.redraw())
            }
            PanelEvent::Key { key, .. } => self.key(key, now),
            PanelEvent::Scroll { x, y, lines } => Ok(self.scroll_by(x, y, lines)),
            PanelEvent::ThemeChanged { revision } => {
                if let Ok(snapshot) = self.ctx.theme.with(|theme| theme.snapshot())
                    && snapshot.revision == revision
                {
                    self.palette = Palette::from_theme(&snapshot);
                }
                Ok(self.redraw())
            }
            _ => Ok(PanelUpdate::default()),
        }
    }
}
