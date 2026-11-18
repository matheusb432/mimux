use std::{collections::VecDeque, sync::Arc};

use gtl_client::terminal_diff::pages::TerminalPageSession;
use gtl_wire::terminal_diff::{
    Row,
    pages::{FileLayout, RowWindow},
};
use tokio::sync::Mutex;

const CACHE_BYTES_MAX: usize = 8 * 1024 * 1024;
const CACHE_PAGES_MAX: usize = 32;

#[derive(Clone)]
pub(super) struct Session(Arc<Mutex<TerminalPageSession>>);

impl Session {
    pub fn new(session: TerminalPageSession) -> Self {
        Self(Arc::new(Mutex::new(session)))
    }
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub async fn rows(&self, window: RowWindow) -> anyhow::Result<Vec<Row>> {
        Ok(self.0.lock().await.rows(window).await?)
    }
    pub async fn search(&self, query: &str) -> anyhow::Result<Vec<Vec<usize>>> {
        Ok(self.0.lock().await.search(query).await?)
    }
    pub async fn copy(
        &self,
        selection: &gtl_wire::terminal_diff::pages::CopySelection,
    ) -> anyhow::Result<String> {
        Ok(self.0.lock().await.copy(selection).await?)
    }
}

pub(super) struct Pages {
    pub session: Session,
    pub full: bool,
    pub layouts: Vec<FileLayout>,
    pub paths: Vec<String>,
    pub failed: bool,
    cached: VecDeque<Page>,
    bytes: usize,
}

struct Page {
    window: RowWindow,
    rows: Vec<Row>,
    bytes: usize,
}

impl Pages {
    pub fn new(session: Session, full: bool, layouts: Vec<FileLayout>, paths: Vec<String>) -> Self {
        Self {
            session,
            full,
            layouts,
            paths,
            failed: false,
            cached: VecDeque::new(),
            bytes: 0,
        }
    }

    pub fn row(&self, file: usize, index: usize) -> Option<&Row> {
        self.cached.iter().rev().find_map(|page| {
            (page.window.file() == file)
                .then(|| {
                    index
                        .checked_sub(page.window.start())
                        .and_then(|offset| page.rows.get(offset))
                })
                .flatten()
        })
    }

    pub fn locate(&self, file: usize, matches: impl Fn(&Row) -> bool) -> Option<usize> {
        self.cached
            .iter()
            .rev()
            .filter(|page| page.window.file() == file)
            .find_map(|page| {
                page.rows
                    .iter()
                    .position(&matches)
                    .map(|row| page.window.start() + row)
            })
    }

    pub fn insert(&mut self, window: RowWindow, rows: Vec<Row>) {
        let bytes = rows
            .iter()
            .map(|row| {
                std::mem::size_of::<Row>()
                    + row.text.len()
                    + row.syntax.len() * std::mem::size_of::<gtl_wire::viewer::ViewerCodeSpan>()
            })
            .sum();
        self.cached.push_back(Page {
            window,
            rows,
            bytes,
        });
        self.bytes += bytes;
        while self.cached.len() > 1
            && (self.bytes > CACHE_BYTES_MAX || self.cached.len() > CACHE_PAGES_MAX)
        {
            if let Some(removed) = self.cached.pop_front() {
                self.bytes -= removed.bytes;
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct RowRequest {
    pub session: Session,
    pub window: RowWindow,
}

pub(super) struct RowRead {
    pub request: RowRequest,
    pub result: anyhow::Result<Vec<Row>>,
}

#[derive(Clone)]
pub(super) struct SearchRequest {
    pub session: Session,
    pub query: String,
}

pub(super) struct SearchRead {
    pub request: SearchRequest,
    pub result: anyhow::Result<Vec<Vec<usize>>>,
}

pub(super) struct CopyRequest {
    pub session: Session,
    pub selection: gtl_wire::terminal_diff::pages::CopySelection,
}
