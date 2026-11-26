use std::{collections::VecDeque, sync::Arc};

use leptos::{prelude::*, task::spawn_local};

use super::api::list_directory::{self, DirectoryListing, DirectoryListingResource, ListDirectory};
use crate::shared::grpc::RequestError;

const DIRECTORY_CACHE_CAPACITY: usize = 32;
const DIRECTORY_CACHE_ENTRIES_MAX: usize = 100_000;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum PageLoadState {
    Ready,
    Loading,
    Failed(RequestError),
}

#[derive(Clone, Debug)]
pub(super) struct DirectoryPages {
    request: ListDirectory,
    first_page: Arc<DirectoryListing>,
    listing: DirectoryListing,
    load_state: PageLoadState,
}

#[derive(Clone, Debug, Default)]
pub(super) struct DirectoryPageCache {
    directories: VecDeque<Arc<DirectoryPages>>,
}

impl DirectoryPageCache {
    pub(super) fn home_path(&self) -> Option<&str> {
        self.directories
            .iter()
            .find(|pages| pages.request.target == list_directory::DirectoryTarget::Home)
            .map(|pages| pages.listing.path.as_str())
    }

    pub(super) fn is_loading(&self, request: &ListDirectory) -> bool {
        self.get(request)
            .is_some_and(|pages| pages.load_state == PageLoadState::Loading)
    }

    fn get(&self, request: &ListDirectory) -> Option<&Arc<DirectoryPages>> {
        self.directories
            .iter()
            .find(|pages| pages.request == *request)
    }

    fn get_mut(&mut self, request: &ListDirectory) -> Option<&mut DirectoryPages> {
        self.directories
            .iter_mut()
            .find(|pages| pages.request == *request)
            .map(Arc::make_mut)
    }

    fn receive(&mut self, request: ListDirectory, first_page: Arc<DirectoryListing>) {
        let previous = self
            .directories
            .iter()
            .position(|pages| pages.request == request)
            .and_then(|index| self.directories.remove(index));
        let pages = match previous {
            Some(pages) if Arc::ptr_eq(&pages.first_page, &first_page) => pages,
            _ => Arc::new(DirectoryPages {
                request,
                listing: (*first_page).clone(),
                first_page,
                load_state: PageLoadState::Ready,
            }),
        };
        self.directories.push_back(pages);
        self.prune();
    }

    fn prune(&mut self) {
        let mut entries = self
            .directories
            .iter()
            .map(|pages| pages.listing.entries.len())
            .sum::<usize>();
        while self.directories.len() > 1
            && (self.directories.len() > DIRECTORY_CACHE_CAPACITY
                || entries > DIRECTORY_CACHE_ENTRIES_MAX)
        {
            if let Some(pages) = self.directories.pop_front() {
                entries -= pages.listing.entries.len();
            }
        }
    }
}

impl DirectoryPages {
    pub(super) fn listing(&self, request: &ListDirectory) -> Option<&DirectoryListing> {
        (self.request == *request).then_some(&self.listing)
    }

    pub(super) fn load_state(&self) -> &PageLoadState {
        &self.load_state
    }

    fn begin_page(&mut self, request: &ListDirectory) -> Option<String> {
        if self.request != *request || self.load_state == PageLoadState::Loading {
            return None;
        }
        let token = self.listing.next_page_token.clone()?;
        self.load_state = PageLoadState::Loading;
        Some(token)
    }

    fn finish_page(
        &mut self,
        request: &ListDirectory,
        token: &str,
        result: Result<DirectoryListing, RequestError>,
    ) {
        if self.request != *request || self.listing.next_page_token.as_deref() != Some(token) {
            return;
        }
        match result {
            Ok(mut page)
                if page.path == self.listing.path
                    && page.next_page_token.as_deref() != Some(token)
                    && self
                        .listing
                        .entries
                        .len()
                        .saturating_add(page.entries.len())
                        <= DIRECTORY_CACHE_ENTRIES_MAX =>
            {
                let names = self
                    .listing
                    .entries
                    .iter()
                    .map(|entry| entry.name.as_str())
                    .collect::<std::collections::HashSet<_>>();
                page.entries
                    .retain(|entry| !names.contains(entry.name.as_str()));
                self.listing.entries.extend(page.entries);
                self.listing.next_page_token = page.next_page_token;
                self.load_state = PageLoadState::Ready;
            }
            Ok(_) => self.load_state = PageLoadState::Failed(RequestError::invalid_response()),
            Err(error) => self.load_state = PageLoadState::Failed(error),
        }
    }
}

pub(super) fn use_directory_pages(
    request: Memo<ListDirectory>,
    first_page: DirectoryListingResource,
) -> (Signal<Option<Arc<DirectoryPages>>>, Callback<()>) {
    let cache = expect_context::<super::files_view_state::FilesViewState>().directory_pages();
    Effect::new(move |_| {
        let expected = request.get();
        if let Some((received, Ok(listing))) = first_page.get()
            && received == expected
        {
            cache.update(|cache| cache.receive(received, listing));
        }
    });
    let pages = Signal::derive(move || cache.with(|cache| cache.get(&request.get()).cloned()));
    let load_more = Callback::new(move |()| {
        let expected = request.get_untracked();
        let pending = cache
            .try_update(|cache| {
                let pages = cache.get_mut(&expected)?;
                Some((pages.begin_page(&expected)?, Arc::clone(&pages.first_page)))
            })
            .flatten();
        let Some((token, first_page)) = pending else {
            return;
        };
        let fetch = list_directory::list_directory_page(
            expected.target.clone(),
            expected.show_hidden_files,
            token.clone(),
        );
        spawn_local(async move {
            let result = fetch.await;
            cache.try_update(|cache| {
                let pages = cache
                    .get_mut(&expected)
                    .filter(|pages| Arc::ptr_eq(&pages.first_page, &first_page))?;
                pages.finish_page(&expected, &token, result);
                cache.prune();
                Some(())
            });
        });
    });
    (pages, load_more)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::files::api::list_directory::{DirectoryTarget, FileEntry, FileEntryKind};

    fn listing(name: &str, next: Option<&str>) -> DirectoryListing {
        DirectoryListing {
            path: "/files".into(),
            parent: Some("/".into()),
            entries: vec![FileEntry {
                name: name.into(),
                kind: FileEntryKind::File,
                size: None,
                modified: None,
            }],
            next_page_token: next.map(str::to_owned),
        }
    }

    #[test]
    fn failures_keep_loaded_rows_and_retries_append_once() {
        let request = ListDirectory {
            show_hidden_files: false,
            target: DirectoryTarget::Home,
            generation: 0,
        };
        let mut pages = DirectoryPages {
            request: request.clone(),
            first_page: Arc::new(listing("a", Some("next"))),
            listing: listing("a", Some("next")),
            load_state: PageLoadState::Ready,
        };
        assert_eq!(pages.begin_page(&request).as_deref(), Some("next"));
        assert!(pages.begin_page(&request).is_none());
        pages.finish_page(&request, "next", Err(RequestError::invalid_response()));
        assert_eq!(pages.listing.entries[0].name, "a");
        assert_eq!(pages.begin_page(&request).as_deref(), Some("next"));
        pages.finish_page(&request, "next", Ok(listing("b", None)));
        pages.finish_page(&request, "next", Ok(listing("b", None)));
        assert_eq!(
            pages
                .listing
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert!(pages.begin_page(&request).is_none());
    }

    #[test]
    fn invalidation_discards_late_pages() {
        let request = ListDirectory {
            show_hidden_files: false,
            target: DirectoryTarget::Home,
            generation: 1,
        };
        let mut pages = DirectoryPages {
            request: request.clone(),
            first_page: Arc::new(listing("a", Some("next"))),
            listing: listing("a", Some("next")),
            load_state: PageLoadState::Ready,
        };
        let stale = ListDirectory {
            show_hidden_files: false,
            generation: 0,
            ..request.clone()
        };
        pages.finish_page(&stale, "next", Ok(listing("old", None)));
        assert_eq!(pages.listing.entries[0].name, "a");
        assert_eq!(pages.listing.entries.len(), 1);
        assert!(pages.begin_page(&stale).is_none());
    }

    #[test]
    fn revisiting_keeps_loaded_pages_until_the_first_page_is_refreshed() {
        let request = ListDirectory {
            show_hidden_files: false,
            target: DirectoryTarget::Home,
            generation: 0,
        };
        let first_page = Arc::new(listing("a", Some("next")));
        let mut cache = DirectoryPageCache::default();
        cache.receive(request.clone(), Arc::clone(&first_page));
        cache
            .get_mut(&request)
            .unwrap()
            .finish_page(&request, "next", Ok(listing("b", None)));
        cache.receive(
            ListDirectory {
                show_hidden_files: false,
                target: DirectoryTarget::AbsolutePath("/other".into()),
                generation: 0,
            },
            Arc::new(listing("other", None)),
        );
        cache.receive(request.clone(), Arc::clone(&first_page));
        assert_eq!(
            cache
                .get(&request)
                .unwrap()
                .listing
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert!(
            cache
                .get(&request)
                .unwrap()
                .listing
                .next_page_token
                .is_none()
        );

        cache.receive(request.clone(), Arc::new((*first_page).clone()));
        assert_eq!(cache.get(&request).unwrap().listing.entries.len(), 1);
        assert_eq!(
            cache
                .get(&request)
                .unwrap()
                .listing
                .next_page_token
                .as_deref(),
            Some("next")
        );
    }

    #[test]
    fn directory_cache_evicts_the_least_recently_visited_directory() {
        let mut cache = DirectoryPageCache::default();
        for index in 0..33 {
            cache.receive(
                ListDirectory {
                    show_hidden_files: false,
                    target: DirectoryTarget::AbsolutePath(format!("/{index}")),
                    generation: 0,
                },
                Arc::new(listing("a", None)),
            );
        }
        assert!(
            cache
                .get(&ListDirectory {
                    show_hidden_files: false,
                    target: DirectoryTarget::AbsolutePath("/0".into()),
                    generation: 0
                })
                .is_none()
        );
        assert!(
            cache
                .get(&ListDirectory {
                    show_hidden_files: false,
                    target: DirectoryTarget::AbsolutePath("/32".into()),
                    generation: 0
                })
                .is_some()
        );
        assert_eq!(cache.directories.len(), 32);
    }
}
