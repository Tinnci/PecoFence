//! Backend RPC, subscription, evidence loading, and demo delivery for the board.

use super::*;

impl BoardPanel {
    pub(super) fn send(&mut self, request: Request, pending: Pending, now: Instant) -> Result<()> {
        let payload = encode_request(&request)?;
        let sent = match &mut self.backend {
            Backend::Host => self.ctx.ipc.with(|ipc| ipc.send(&self.ctx.scope, payload)),
            Backend::Demo(demo) => demo.send(&payload, now),
        };
        match sent {
            Ok(token) => {
                self.pending.insert(token, pending);
            }
            Err(error) => {
                let lang = self.lang();
                if pending == Pending::Refresh {
                    self.refresh_operation = None;
                }
                self.say(
                    lang.f("Refresh failed: {}", &[&error.to_string()]),
                    Some(Tone::Danger),
                );
            }
        }
        Ok(())
    }

    pub(super) fn refreshing(&self) -> bool {
        self.pending.values().any(|p| *p == Pending::Refresh) || self.refresh_operation.is_some()
    }

    pub(super) fn refresh(&mut self, now: Instant) -> Result<()> {
        let lang = self.lang();
        if self.refreshing() {
            self.say(lang.t("A refresh is already running.").into(), None);
            return Ok(());
        }
        self.board_since_refresh = false;
        self.send(
            Request::Refresh(RefreshRequest {
                project_id: self.config.project_id.clone(),
                delivery_scope_id: self.config.delivery_scope_id.clone(),
                idempotency_key: IdempotencyKey::new(),
            }),
            Pending::Refresh,
            now,
        )
    }

    /// Load the selected card's evidence for the current revision once.
    pub(super) fn request_evidence(&mut self, now: Instant, retry: bool) -> Result<()> {
        let Some(id) = self.selected.clone() else {
            return Ok(());
        };
        self.request_card_evidence(&id, now, retry)
    }

    pub(super) fn request_card_evidence(
        &mut self,
        id: &RecordId,
        now: Instant,
        retry: bool,
    ) -> Result<()> {
        let Some(board) = &self.board else {
            return Ok(());
        };
        if model::find(board, id).is_none() {
            return Ok(());
        }
        let key = (id.clone(), board.revision);
        let cached = self.evidence.get(&key);
        if matches!(cached, Some(Evidence::Loaded(_)) | Some(Evidence::Loading))
            || (matches!(cached, Some(Evidence::Failed(_))) && !retry)
        {
            return Ok(());
        }
        let Some(subscription_id) = self.server_subscription else {
            return Ok(());
        };
        let request = Request::GetCardEvidence(GetCardEvidenceRequest {
            subscription_id,
            card_id: id.clone(),
            revision: board.revision,
            cursor: None,
            page_size: 200,
        });
        self.evidence.insert(key.clone(), Evidence::Loading);
        self.send(request, Pending::Evidence(key.0, key.1), now)
    }

    pub(super) fn select(&mut self, id: RecordId, open: bool, now: Instant) -> Result<()> {
        if self.selected.as_ref() != Some(&id) {
            self.detail_scroll = 0.0;
            self.selected_evidence = None;
        }
        self.selected = Some(id);
        self.detail_open |= open;
        if self.view == BoardView::Timeline && self.detail_open {
            self.reveal_after_layout = true;
        }
        if self.detail_open {
            self.request_evidence(now, false)?;
        }
        self.reveal_selected();
        Ok(())
    }

    pub(super) fn reveal_selected(&mut self) {
        let (Some(id), Some(region)) = (&self.selected, self.last.board) else {
            return;
        };
        if let Some(card) = self.last.nav.iter().find(|n| &n.id == id) {
            if card.y < self.scroll {
                self.scroll = (card.y - 8.0).max(0.0);
            } else if card.y + card.h > self.scroll + region.h {
                self.scroll = card.y + card.h - region.h + 8.0;
            }
        }
    }

    pub(super) fn accept_board(
        &mut self,
        board: BoardSnapshot,
        subscription: Option<SubscriptionId>,
    ) {
        let lang = self.lang();
        if !self.cursor.accept(&self.config, &board) {
            return;
        }
        if subscription.is_some() {
            self.server_subscription = subscription;
        }
        let mut notes = Vec::new();
        if let Some(previous) = &self.board {
            for (number, from, to) in model::moves(previous, &board) {
                notes.push(lang.f(
                    "{} moved {} → {}",
                    &[&number, from.label(lang), to.label(lang)],
                ));
            }
            for number in model::departures(previous, &board) {
                notes.push(lang.f("{} left the board", &[&number]));
            }
            if notes.is_empty() {
                notes.push(lang.t("no card moved").into());
            }
            for source in model::degraded_sources(&board) {
                notes.push(lang.f("{} did not refresh", &[model::system_label(source)]));
            }
            let tone = if model::degraded_sources(&board).is_empty() {
                None
            } else {
                Some(Tone::Warning)
            };
            self.say(
                lang.f(
                    "Revision {}: {}",
                    &[&board.revision.0.to_string(), &notes.join(" · ")],
                ),
                tone,
            );
        }
        // Selection follows the card identity, wherever the card moved.
        if self
            .selected
            .as_ref()
            .is_some_and(|id| model::find(&board, id).is_none())
        {
            self.selected = None;
            self.detail_open = false;
        }
        self.evidence
            .retain(|(_, revision), _| *revision == board.revision);
        self.load_error = None;
        self.preview_event = None;
        self.board = Some(board);
        self.board_since_refresh = true;
    }

    pub(super) fn handle_envelope(&mut self, bytes: &[u8], now: Instant) -> Result<PanelUpdate> {
        let envelope = decode_event(bytes)?;
        let subscription = envelope.subscription_id;
        match envelope.body {
            Body::Event(Event::Board(board)) => {
                self.accept_board(board, subscription);
                if self.detail_open {
                    self.request_evidence(now, false)?;
                }
            }
            Body::Event(Event::OperationCompleted(done))
                if Some(done.operation_id) == self.refresh_operation =>
            {
                self.refresh_operation = None;
                let lang = self.lang();
                match done.outcome {
                    RefreshOutcome::Completed if !self.board_since_refresh => {
                        self.say(lang.t("Refresh finished. No newer data.").into(), None)
                    }
                    RefreshOutcome::Completed => {}
                    _ => self.say(
                        lang.f(
                            "Refresh failed: {}",
                            &[done.error.as_deref().unwrap_or("—")],
                        ),
                        Some(Tone::Danger),
                    ),
                }
            }
            _ => return Ok(PanelUpdate::default()),
        }
        Ok(self.redraw())
    }

    /// 「在 CI/CD 中跟踪」: resolve the source to one watchlist edit, then ask the composition root
    /// to open the CI/CD fence at it. The demo backend resolves from its own snapshot.
    pub(super) fn track_ci(&mut self, source: SourceRef, now: Instant) -> Result<()> {
        if let Backend::Demo(_) = self.backend {
            let snapshot = crate::ci_watch::demo_snapshot();
            match crate::ci_watch::entry::suggestion_for_source(&snapshot, &source) {
                Some(suggestion) => self.queue_ci_open(&suggestion, &source)?,
                None => {
                    let text = self.lang().t("CI source unavailable").into();
                    self.say(text, Some(Tone::Warning));
                }
            }
            return Ok(());
        }
        self.send(
            Request::SuggestCiWatch(spm_contracts::SuggestCiWatchRequest {
                query: String::new(),
                mode: spm_contracts::CiSuggestMode::Search,
                source: Some(source.clone()),
            }),
            Pending::TrackCi(source),
            now,
        )
    }

    pub(super) fn queue_ci_open(
        &mut self,
        suggestion: &spm_contracts::CiSuggestion,
        source: &SourceRef,
    ) -> Result<()> {
        let edit = crate::ci_watch::entry::suggestion_edit(suggestion)
            .map_err(|e| Error::Invalid(e.into()))?;
        let intent = crate::ci_watch::entry::OpenIntent {
            focus: crate::ci_watch::entry::source_focus(source),
            edit: Some(edit),
        };
        self.outbox.push(HostCommand::AppEvent {
            topic: "ci.open".into(),
            json: serde_json::to_string(&intent).map_err(|e| Error::Invalid(e.to_string()))?,
        });
        Ok(())
    }

    pub(super) fn handle_completion(
        &mut self,
        pending: Pending,
        result: Result<Arc<[u8]>>,
    ) -> Result<()> {
        let lang = self.lang();
        let envelope = result.and_then(|bytes| decode_event(&bytes));
        let body = envelope.map(|e| e.body);
        match (pending, body) {
            (
                Pending::TrackCi(source),
                Ok(Body::Response(Response::SuggestCiWatch(suggestions))),
            ) => match suggestions.items.first() {
                Some(suggestion) => self.queue_ci_open(suggestion, &source)?,
                None => self.say(lang.t("CI source unavailable").into(), Some(Tone::Warning)),
            },
            (Pending::TrackCi(_), _) => {
                self.say(lang.t("CI source unavailable").into(), Some(Tone::Warning))
            }
            (Pending::Refresh, Ok(Body::Response(Response::Refresh(response)))) => {
                self.refresh_operation = Some(response.operation_id);
                self.say(
                    lang.t("Refresh accepted. Waiting for new data.").into(),
                    None,
                );
            }
            (
                Pending::Evidence(id, revision),
                Ok(Body::Response(Response::GetCardEvidence(response))),
            ) => {
                let valid = response.card_id == id
                    && response.revision == revision
                    && response.validate().is_ok();
                self.evidence.insert(
                    (id, revision),
                    if valid {
                        Evidence::Loaded(response)
                    } else {
                        Evidence::Failed("the response belongs to another card or revision".into())
                    },
                );
            }
            (Pending::Evidence(id, revision), Ok(Body::Error(error))) => {
                self.evidence
                    .insert((id, revision), Evidence::Failed(error.message));
            }
            (
                Pending::Briefing(revision),
                Ok(Body::Response(Response::BuildBriefing(response))),
            ) => {
                let current = self.board.as_ref().map(|b| b.revision);
                if response.revision != revision || current != Some(revision) {
                    self.say(
                        lang.t("The summary is for an older revision. Copy it again.")
                            .into(),
                        Some(Tone::Warning),
                    );
                } else {
                    match self
                        .ctx
                        .clipboard
                        .as_ref()
                        .ok_or_else(|| Error::Backend("clipboard unavailable".into()))
                        .and_then(|c| c.with(|c| c.write_text(&self.ctx.scope, response.text)))
                    {
                        Ok(_) => self.say(
                            lang.f("Summary copied (rev {}).", &[&revision.0.to_string()]),
                            Some(Tone::Info),
                        ),
                        Err(error) => self.say(error.to_string(), Some(Tone::Danger)),
                    }
                }
            }
            (
                Pending::Navigate(source),
                Ok(Body::Response(Response::ResolveNavigation(response))),
            ) => {
                // The daemon names a configured origin and a record path; only an
                // origin in this panel's config can become a link.
                let system = model::system_label(source.system);
                use crate::navigation::{LinkError, OpenError};
                match crate::navigation::open(
                    &self.ctx,
                    &self.config.navigation_origins,
                    &response.targets,
                ) {
                    Ok(link) => self.say(
                        lang.f("Opened {}", &[model::system_label(link.system)]),
                        Some(Tone::Info),
                    ),
                    Err(OpenError::Host(error)) => self.say(
                        lang.f("{} did not open: {}", &[system, &error.to_string()]),
                        Some(Tone::Danger),
                    ),
                    Err(OpenError::Link(LinkError::BadPath)) => self.say(
                        lang.f("{} sent an invalid link. Nothing opened.", &[system]),
                        Some(Tone::Danger),
                    ),
                    Err(OpenError::Link(_)) => self.say(
                        lang.f("{} has no configured link. Nothing opened.", &[system]),
                        Some(Tone::Warning),
                    ),
                }
            }
            (Pending::Refresh, other) => {
                self.refresh_operation = None;
                let message = match other {
                    Ok(Body::Error(error)) => error.message,
                    Err(error) => error.to_string(),
                    _ => "unexpected response".into(),
                };
                self.say(
                    lang.f("Refresh failed: {}", &[&message]),
                    Some(Tone::Danger),
                );
            }
            (Pending::Evidence(id, revision), other) => {
                let message = match other {
                    Err(error) => error.to_string(),
                    _ => "unexpected response".into(),
                };
                self.evidence
                    .insert((id, revision), Evidence::Failed(message));
            }
            (_, Ok(Body::Error(error))) => self.say(error.message, Some(Tone::Danger)),
            (_, Err(error)) => self.say(error.to_string(), Some(Tone::Danger)),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn deliver_demo(&mut self, now: Instant) -> Result<PanelUpdate> {
        let events = match &mut self.backend {
            Backend::Demo(demo) => demo.due(now),
            Backend::Host => Vec::new(),
        };
        let mut update = PanelUpdate::default();
        for event in events {
            update.merge(self.handle(event, now)?);
        }
        Ok(update)
    }
}
