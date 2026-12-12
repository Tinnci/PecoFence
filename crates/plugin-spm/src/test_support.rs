use pecofence_plugin_api::*;
use spm_contracts::Request;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct Calls {
    pub(crate) subscriptions: Cell<usize>,
    pub(crate) send_count: Cell<usize>,
    pub(crate) requests: RefCell<Vec<Request>>,
    pub(crate) copied: RefCell<Vec<String>>,
    pub(crate) cancelled: RefCell<Vec<Token>>,
    pub(crate) opened: Cell<u64>,
    pub(crate) opened_uris: RefCell<Vec<String>>,
}

struct Mock(Rc<Calls>, Option<ThemeSnapshot>);

impl ScopeLease for Mock {
    fn id(&self) -> ScopeId {
        ScopeId(1)
    }
    fn generation(&self) -> u64 {
        1
    }
    fn is_open(&self) -> bool {
        true
    }
}

impl IpcService for Mock {
    fn subscribe(&self, _: &ScopeHandle, _: Query) -> Result<Token> {
        self.0.subscriptions.set(self.0.subscriptions.get() + 1);
        Ok(Token(1))
    }
    fn send(&self, scope: &ScopeHandle, bytes: Arc<[u8]>) -> Result<Token> {
        scope.check()?;
        let count = self.0.send_count.get() + 1;
        self.0.send_count.set(count);
        if let Ok(request) = serde_json::from_slice::<Request>(&bytes) {
            self.0.requests.borrow_mut().push(request);
        }
        Ok(Token(count as u64 + 1))
    }
    fn cancel(&self, token: Token) -> Result<()> {
        self.0.cancelled.borrow_mut().push(token);
        Ok(())
    }
}

impl ClipboardService for Mock {
    fn write_text(&self, scope: &ScopeHandle, text: String) -> Result<Token> {
        scope.check()?;
        self.0.copied.borrow_mut().push(text);
        Ok(Token(99))
    }
}

impl NavigationService for Mock {
    fn open(&self, _: &ScopeHandle, target: ExternalTarget) -> Result<Token> {
        self.0.opened.set(self.0.opened.get() + 1);
        self.0.opened_uris.borrow_mut().push(target.https_uri);
        Ok(Token(99))
    }
}

impl RenderService for Mock {
    fn measure(&self, _: &TextSpec, _: f32) -> Result<TextMetrics> {
        Err(Error::Revoked)
    }
    fn invalidate(&self, _: MountKey, _: Option<RectDip>) -> Result<()> {
        Ok(())
    }
}

impl ThemeService for Mock {
    fn snapshot(&self) -> Result<Arc<ThemeSnapshot>> {
        self.1.clone().map(Arc::new).ok_or(Error::Revoked)
    }
}

fn capability<S: ?Sized + 'static>(
    service: Box<S>,
    scope: &ScopeHandle,
    keep: &mut Vec<Rc<dyn Any>>,
) -> Capability<S> {
    let cell = Rc::new(ServiceCell::new(1, service));
    let capability = Capability::new(&cell, scope.clone());
    keep.push(cell);
    capability
}

pub(crate) fn mock_context(
    theme: Option<ThemeSnapshot>,
    with_clipboard: bool,
) -> (PluginContext, Rc<Calls>, Vec<Rc<dyn Any>>) {
    let calls = Rc::new(Calls::default());
    let lease: Rc<dyn ScopeLease> = Rc::new(Mock(calls.clone(), None));
    let scope = ScopeHandle::from_lease(&lease);
    let mut keep: Vec<Rc<dyn Any>> = vec![Rc::new(lease)];
    let m = || Box::new(Mock(calls.clone(), theme.clone()));
    let ctx = PluginContext {
        scope: scope.clone(),
        render: capability::<dyn RenderService>(m(), &scope, &mut keep),
        theme: capability::<dyn ThemeService>(m(), &scope, &mut keep),
        ipc: capability::<dyn IpcService>(m(), &scope, &mut keep),
        clipboard: with_clipboard
            .then(|| capability::<dyn ClipboardService>(m(), &scope, &mut keep)),
        navigation: Some(capability::<dyn NavigationService>(m(), &scope, &mut keep)),
    };
    (ctx, calls, keep)
}

pub(crate) fn paper_theme(paper: PaperStyle, hc: bool) -> ThemeSnapshot {
    let mut theme = ThemeSnapshot::dark();
    theme.paper.style = paper;
    theme.high_contrast = hc;
    if hc {
        theme.surface_panel = [0.0, 0.0, 0.0, 1.0];
        theme.text_primary = [1.0; 4];
        theme.text_secondary = [1.0; 4];
        theme.accent = [1.0, 1.0, 0.0, 1.0];
    }
    theme
}
