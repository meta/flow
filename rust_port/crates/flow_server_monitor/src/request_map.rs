/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// The Flow server monitor sends requests to the server. When the server responds, we need to know
// which client to forward the response to. The RequestMap keeps track of this info.
//
// A `--wait-for-filesystem` request is registered here *before* its sync runs (not only after it has
// been sent), so that if the server dies while the sync is still in flight, `requeue_stalled_requests`
// can find and re-queue it rather than losing it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;

use flow_server_env::monitor_prot;
use flow_server_env::server_command_with_context::ServerCommandWithContext;

use crate::flow_server_monitor_connection::EphemeralConnection;
use crate::flow_server_monitor_connection::ServerConnection;

/// Maps a generated request id to an in-flight request's value. Generic over the value so the id
/// bookkeeping can be unit-tested without a real `EphemeralConnection`; the process-wide instance
/// stores `(request, client)`.
struct RequestMap<V> {
    map: BTreeMap<String, V>,
    last_id: i32,
}

impl<V> RequestMap<V> {
    fn new() -> Self {
        Self {
            map: BTreeMap::new(),
            last_id: 0,
        }
    }

    fn add(&mut self, value: V) -> monitor_prot::RequestId {
        self.last_id += 1;
        let request_id = format!("Request {}", self.last_id);
        self.map.insert(request_id.clone(), value);
        request_id
    }

    fn owns_completion<T>(
        &self,
        current: &Arc<T>,
        origin: &Arc<T>,
        request_id: &monitor_prot::RequestId,
    ) -> bool {
        Arc::ptr_eq(current, origin) && self.map.contains_key(request_id)
    }

    fn remove(&mut self, request_id: &monitor_prot::RequestId) -> Option<V> {
        self.map.remove(request_id)
    }

    fn remove_if(
        &mut self,
        request_id: &monitor_prot::RequestId,
        pred: impl FnOnce(&V) -> bool,
    ) -> Option<V> {
        if !pred(self.map.get(request_id)?) {
            return None;
        }
        self.map.remove(request_id)
    }

    fn remove_all(&mut self) -> Vec<V> {
        std::mem::take(&mut self.map).into_values().collect()
    }

    fn cardinal(&self) -> usize {
        self.map.len()
    }
}

type Entry = (ServerCommandWithContext, Arc<EphemeralConnection>);

static STATE: std::sync::LazyLock<Mutex<RequestMap<Entry>>> =
    std::sync::LazyLock::new(|| Mutex::new(RequestMap::new()));

pub fn add(
    request: ServerCommandWithContext,
    client: Arc<EphemeralConnection>,
) -> monitor_prot::RequestId {
    STATE.lock().unwrap().add((request, client))
}

pub(crate) fn owns_completion(
    current: &Arc<ServerConnection>,
    origin: &Arc<ServerConnection>,
    request_id: &monitor_prot::RequestId,
) -> bool {
    STATE
        .lock()
        .expect("request map lock poisoned")
        .owns_completion(current, origin, request_id)
}

pub fn remove(request_id: &monitor_prot::RequestId) -> Option<Entry> {
    STATE.lock().unwrap().remove(request_id)
}

/// Removes the entry only if its client has disconnected, so a finished sync doesn't forward a
/// request nobody will read.
pub(crate) fn remove_if_client_closed(request_id: &monitor_prot::RequestId) -> Option<Entry> {
    STATE
        .lock()
        .expect("request map lock poisoned")
        .remove_if(request_id, |(_, client)| client.is_closed())
}

pub fn remove_all() -> Vec<Entry> {
    STATE.lock().unwrap().remove_all()
}

pub fn cardinal() -> usize {
    STATE.lock().unwrap().cardinal()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::RequestMap;

    #[test]
    fn add_yields_unique_ids_and_cardinal_counts() {
        let mut map: RequestMap<i32> = RequestMap::new();
        assert_eq!(map.cardinal(), 0);
        let first = map.add(10);
        let second = map.add(20);
        assert_ne!(first, second, "each add gets a fresh id");
        assert_eq!(map.cardinal(), 2);
    }

    #[test]
    fn remove_is_idempotent() {
        // Whoever removes an id first owns the value; a second remove gets `None`. This is what lets
        // the fail-closed path and a concurrent server-death requeue agree on answering the client
        // exactly once.
        let mut map: RequestMap<i32> = RequestMap::new();
        let id = map.add(42);
        assert_eq!(map.remove(&id), Some(42));
        assert_eq!(map.remove(&id), None);
        assert_eq!(map.cardinal(), 0);
    }

    #[test]
    fn remove_if_removes_only_matching_entries() {
        let mut map: RequestMap<i32> = RequestMap::new();
        let open = map.add(1);
        let closed = map.add(2);
        assert_eq!(
            map.remove_if(&open, |v| *v == 2),
            None,
            "a live entry stays"
        );
        assert_eq!(map.remove_if(&closed, |v| *v == 2), Some(2));
        assert_eq!(
            map.remove_if(&closed, |_| true),
            None,
            "a missing id is a no-op"
        );
        assert_eq!(
            map.remove(&open),
            Some(1),
            "the live entry is still owned by the map"
        );
    }

    #[test]
    fn requeued_request_can_only_be_released_by_its_current_generation() {
        let old = Arc::new(1);
        let current = Arc::new(1);
        let mut map = RequestMap::new();
        let old_id = map.add("client");
        assert!(map.owns_completion(&old, &Arc::clone(&old), &old_id));

        assert_eq!(map.remove_all(), vec!["client"]);
        assert!(!map.owns_completion(&old, &old, &old_id));
        let current_id = map.add("client");

        // Neither a completed sync from the old server nor its old registration can release
        // the retried request. A current success leaves the entry for the server response.
        assert!(!map.owns_completion(&current, &old, &old_id));
        assert!(!map.owns_completion(&current, &current, &old_id));
        assert!(!map.owns_completion(&current, &old, &current_id));
        assert!(map.owns_completion(&current, &current, &current_id));
        assert_eq!(map.remove(&current_id), Some("client"));
        assert!(!map.owns_completion(&current, &current, &current_id));
    }

    #[test]
    fn stale_failure_cannot_answer_a_requeued_client() {
        let old = Arc::new(1);
        let current = Arc::new(2);
        let mut map = RequestMap::new();
        let old_id = map.add("client");
        assert_eq!(map.remove_all(), vec!["client"]);
        let current_id = map.add("client");

        assert!(!map.owns_completion(&current, &old, &old_id));
        assert_eq!(map.remove(&old_id), None);
        assert!(map.owns_completion(&current, &current, &current_id));
        assert_eq!(map.remove(&current_id), Some("client"));
        assert_eq!(map.remove(&current_id), None);
        assert!(map.remove_all().is_empty());
    }
}
