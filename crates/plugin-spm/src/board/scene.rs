//! Scene preparation and node conversion for the board.

use super::*;

impl BoardPanel {
    /// Build the frame with an explicit clock and measurer (tests use a heuristic).
    pub fn prepare(&mut self, input: FrameInput, measure: &dyn text::Measure) -> Result<Scene> {
        let mount_key = self.mount.ok_or(Error::Closed)?;
        self.locale = input.locale;
        let lang = self.lang();
        self.frame_revision += 1;
        let scale = ContentScale::new(input.viewport, input.text_scale);
        let viewport = scale.logical_viewport();
        let fitter = Fitter::new(measure, scale.factor(), &self.fit_cache);
        let demo = match &self.backend {
            Backend::Demo(demo) => Some((
                demo.step(),
                demo::step_count(),
                demo::STEP_NOTES[demo.step()],
            )),
            Backend::Host => None,
        };
        let now = match (&self.backend, &self.board) {
            (Backend::Demo(_), Some(board)) => board.computed_at,
            _ => chrono::Utc::now(),
        };
        let waiting = matches!(self.backend, Backend::Host)
            && self.board.is_none()
            && self.started.elapsed() >= LIVE_WAIT;
        let visible = input.exposure != Exposure::Hidden && input.active;
        let mut layout = Layout::default();
        // Clamp the scroll offsets to the content, then lay out again if they moved.
        for _ in 0..2 {
            let evidence = match (&self.board, &self.selected) {
                (Some(board), Some(id)) => match self.evidence.get(&(id.clone(), board.revision)) {
                    Some(Evidence::Loading) | None => EvidenceView::Loading,
                    Some(Evidence::Failed(e)) => EvidenceView::Failed(e),
                    Some(Evidence::Loaded(e)) => EvidenceView::Loaded(e),
                },
                _ => EvidenceView::None,
            };
            let status = self.status.as_ref().map(|(s, t)| (s.as_str(), *t));
            let layout_input = Input {
                board: self.board.as_ref(),
                ci: &self.ci,
                view: self.view,
                zoom: self.zoom,
                evidence_open: self.evidence_open,
                previous_error: self.load_error.as_deref(),
                loading_hint: waiting
                    .then(|| lang.t("Waiting for SPM. It has not sent a board yet.")),
                filter: &self.filter,
                selected: self.selected.as_ref(),
                detail_open: self.detail_open,
                collapsed: &self.collapsed,
                tab: self.tab,
                done_open: self.done_open,
                scroll: self.scroll,
                detail_scroll: self.detail_scroll,
                evidence,
                preview_event: self.preview_event.as_ref().map(|(_, e)| e.as_str()),
                preview_evidence: match (&self.board, &self.preview_event) {
                    (Some(board), Some((id, _))) => {
                        match self.evidence.get(&(id.clone(), board.revision)) {
                            Some(Evidence::Loaded(e)) => EvidenceView::Loaded(e),
                            Some(Evidence::Failed(e)) => EvidenceView::Failed(e),
                            _ => EvidenceView::Loading,
                        }
                    }
                    _ => EvidenceView::None,
                },
                selected_evidence: self.selected_evidence.as_deref(),
                status,
                demo,
                refreshing: self.refreshing(),
                capsule: input.presentation == Presentation::Capsule,
                now,
                lang,
            };
            layout = if visible {
                layout::build(&layout_input, viewport, &self.palette, &fitter)
            } else {
                Layout::default()
            };
            if self.reveal_after_layout && visible {
                self.reveal_after_layout = false;
                if let (Some(id), Some(region)) = (&self.selected, layout.board) {
                    if let Some(card) = layout.nav.iter().find(|n| &n.id == id) {
                        if card.y < self.scroll {
                            self.scroll = card.y.max(0.0);
                        } else if card.y + card.h > self.scroll + region.h {
                            self.scroll = (card.y + card.h - region.h + 8.0).max(0.0);
                        }
                    }
                }
                continue;
            }
            let max_scroll = layout
                .board
                .map_or(0.0, |r| (layout.board_content - r.h).max(0.0));
            let detail_region = layout.detail.map_or(0.0, |r| r.h - 120.0);
            let max_detail = (layout.detail_content - detail_region.max(0.0)).max(0.0);
            let (scroll, detail_scroll) = (
                self.scroll.min(max_scroll),
                self.detail_scroll.min(max_detail),
            );
            if scroll == self.scroll && detail_scroll == self.detail_scroll {
                break;
            }
            self.scroll = scroll;
            self.detail_scroll = detail_scroll;
        }
        self.find_bounds = layout
            .nodes
            .iter()
            .find(|n| n.key == "find:bg")
            .map(|n| scale.rect(n.rect));
        let nodes = self.scene_nodes(&layout.nodes, &scale, viewport);
        self.targets = layout.targets.clone();
        self.last = layout;
        let scene = Scene::new(
            FrameIdentity {
                mount_key,
                frame_revision: self.frame_revision,
                layout_revision: self.layout_revision,
                theme_epoch: input.theme_epoch,
                device_epoch: input.device_epoch,
            },
            input.viewport,
            nodes,
        )?;
        self.layout_revision = self
            .layout_tracker
            .update(scene.hit_tree(), self.view_revision)?;
        self.prepared_view_revision = self.view_revision;
        Ok(scene.with_layout_revision(self.layout_revision))
    }

    /// Stable scene ids per node key, never reused for another key.
    pub(super) fn scene_nodes(
        &mut self,
        drafts: &[Draft],
        scale: &ContentScale,
        viewport: RectDip,
    ) -> Vec<SceneNode> {
        let mut nodes = vec![SceneNode {
            id: 1,
            parent: None,
            rect: scale.rect(viewport),
            role: "pane".into(),
            name: "Evidence board".into(),
            text: String::new(),
            action: None,
            style: NodeStyle {
                size: design::BODY,
                weight: 400,
                font: FontRole::Text,
                foreground: self.palette.primary,
                // Dense text needs a calm surface: other windows must not show through.
                fill: Some({
                    let [r, g, b, _] = self.palette.base;
                    [r, g, b, if self.palette.hc { 1.0 } else { 0.97 }]
                }),
                stroke: None,
                radius: 0.0,
                text_inset: [0.0; 2],
                align: TextAlign::TopLeading,
                path: None,
            },
        }];
        let mut seen = std::collections::HashSet::new();
        for draft in drafts {
            let id = match self.ids.get(&draft.key) {
                Some(id) => *id,
                None => {
                    let id = self.next_id;
                    self.next_id += 1;
                    self.ids.insert(draft.key.clone(), id);
                    id
                }
            };
            if !seen.insert(id) {
                continue;
            }
            let mut style = draft.style.clone();
            style.size *= scale.factor();
            style.radius *= scale.factor();
            nodes.push(SceneNode {
                id,
                parent: Some(1),
                rect: scale.rect(draft.rect),
                role: draft.role.into(),
                name: draft.name.clone(),
                text: draft.text.clone(),
                action: draft.action.map(|i| ACTION_BASE + i as u64),
                style,
            });
        }
        self.ids
            .retain(|key, _| drafts.iter().any(|d| &d.key == key));
        nodes
    }
}
