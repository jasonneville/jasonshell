//! Latest-wins save queue of the island panel size commit: back-to-back commits must end with the newest size saved,
//! whatever order their blocking tasks run in.

use super::*;
use std::sync::{Arc, Mutex};

fn recorder() -> (Arc<Mutex<Vec<(u32, u32)>>>, impl Fn(u32, u32) + Clone) {
    let saved = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&saved);
    (saved, move |width, height| {
        sink.lock().unwrap().push((width, height));
    })
}

#[test]
fn two_back_to_back_commits_end_with_the_latest_size_saved() {
    let pending = Mutex::new(None);
    let save_lock = Mutex::new(());
    let (saved, save) = recorder();
    queue_size(&pending, 400, 620);
    queue_size(&pending, 700, 880);
    // Both blocking tasks run, in either order: the first saves the latest, the second finds nothing to do.
    save_latest(&pending, &save_lock, &save);
    save_latest(&pending, &save_lock, &save);
    assert_eq!(*saved.lock().unwrap(), vec![(700, 880)]);
}

#[test]
fn an_older_task_that_runs_last_cannot_overwrite_a_newer_size() {
    let pending = Mutex::new(None);
    let save_lock = Mutex::new(());
    let (saved, save) = recorder();
    queue_size(&pending, 400, 620);
    save_latest(&pending, &save_lock, &save);
    queue_size(&pending, 700, 880);
    save_latest(&pending, &save_lock, &save);
    // The first commit's task arrives late: nothing newer than what was saved is pending.
    save_latest(&pending, &save_lock, &save);
    assert_eq!(*saved.lock().unwrap(), vec![(400, 620), (700, 880)]);
}

#[test]
fn concurrent_tasks_save_in_a_serialised_order_and_the_latest_wins() {
    let pending = Arc::new(Mutex::new(None));
    let save_lock = Arc::new(Mutex::new(()));
    let (saved, save) = recorder();
    for step in 0..20u32 {
        queue_size(&pending, 380 + step, 600);
    }
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let (pending, save_lock, save) =
                (Arc::clone(&pending), Arc::clone(&save_lock), save.clone());
            std::thread::spawn(move || save_latest(&pending, &save_lock, &save))
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(*saved.lock().unwrap(), vec![(399, 600)]);
}
