use super::super::*;
use pecofence_plugin_api::{
    Exposure, Grouping, InstanceKey, MountContext, MountKey, PanelEvent, PanelInstance,
    Presentation, StopReason,
};
use std::time::Duration;

#[derive(Clone)]
pub(crate) struct PanelHandle {
    pub(super) key: InstanceKey,
    pub(super) panel: Rc<RefCell<Box<dyn PanelInstance>>>,
    pub(super) presentation: Rc<Cell<Presentation>>,
    pub(super) grouping: Rc<Cell<Grouping>>,
    pub(super) exposure: Rc<Cell<Exposure>>,
    pub(super) active: Rc<Cell<bool>>,
    pub(super) theme_revision: Rc<Cell<u64>>,
}

impl PanelHandle {
    pub(crate) fn new(key: InstanceKey, panel: Box<dyn PanelInstance>) -> Self {
        let presentation = panel.initial_presentation();
        Self {
            key,
            panel: Rc::new(RefCell::new(panel)),
            presentation: Rc::new(Cell::new(presentation)),
            grouping: Rc::new(Cell::new(Grouping::Single)),
            exposure: Rc::new(Cell::new(Exposure::Desktop)),
            active: Rc::new(Cell::new(true)),
            theme_revision: Rc::new(Cell::new(0)),
        }
    }

    pub(crate) fn key(&self) -> InstanceKey {
        self.key
    }

    pub(crate) fn stop(&mut self, reason: StopReason) {
        self.panel.borrow_mut().begin_stop(reason);
    }

    pub(crate) fn event(
        &self,
        event: PanelEvent,
    ) -> pecofence_plugin_api::Result<pecofence_plugin_api::PanelUpdate> {
        if let PanelEvent::VisibilityChanged { visible } = &event {
            self.exposure.set(if *visible {
                Exposure::Desktop
            } else {
                Exposure::Hidden
            });
            self.active.set(*visible);
        }
        let update = self.panel.borrow_mut().event(event)?;
        for command in &update.commands {
            if let pecofence_plugin_api::HostCommand::RequestMode(mode) = command {
                self.set_presentation(*mode);
            }
        }
        Ok(update)
    }

    pub(crate) fn mount(&self, context: MountContext) -> pecofence_plugin_api::Result<()> {
        self.panel.borrow_mut().mount(context)
    }

    pub(crate) fn unmount(&self, key: MountKey) {
        self.panel.borrow_mut().unmount(key);
    }

    pub(crate) fn set_presentation(&self, presentation: Presentation) {
        self.presentation.set(presentation);
    }

    pub(crate) fn presentation(&self) -> Presentation {
        self.presentation.get()
    }

    pub(crate) fn exposure(&self) -> Exposure {
        self.exposure.get()
    }

    pub(crate) fn next_wake_after(&self) -> Option<Duration> {
        self.panel.borrow().next_wake_after()
    }

    pub(crate) fn menu_items(&self) -> Vec<pecofence_plugin_api::PanelMenuItem> {
        self.panel
            .try_borrow()
            .map(|panel| panel.menu_items())
            .unwrap_or_default()
    }

    pub(crate) fn set_container_state(&self, grouping: Grouping, exposure: Exposure, active: bool) {
        self.grouping.set(grouping);
        self.exposure.set(exposure);
        self.active.set(active);
    }
}
