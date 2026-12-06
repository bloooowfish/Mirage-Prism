use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::SqPackReaderPool;
use crate::worker_pool::WorkerPool;

type PoolTask = Box<dyn FnOnce(&mut SqPackReaderPool) + Send>;

#[test]
fn worker_pool_map_chunks_keeps_input_order_across_many_chunks() {
    let pool = WorkerPool::new(3);
    let items: Vec<u32> = (0..103).collect();
    let out = pool.map_chunks(items.clone(), |chunk, _| {
        chunk.into_iter().map(|v| v * 2).collect()
    });
    assert_eq!(out, items.iter().map(|v| v * 2).collect::<Vec<_>>());
    let ordered = pool.run_all((0..17u32).map(|i| move |_: &mut _| i).collect());
    assert_eq!(ordered, (0..17).collect::<Vec<_>>());
}

#[test]
fn worker_pool_foreground_completes_while_background_blocks_every_worker() {
    let pool = Arc::new(WorkerPool::new(1));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let log = Arc::new(Mutex::new(Vec::new()));

    let background = {
        let pool = Arc::clone(&pool);
        let log = Arc::clone(&log);
        std::thread::spawn(move || {
            let tasks: Vec<PoolTask> = vec![
                Box::new(move |_: &mut SqPackReaderPool| {
                    started_tx.send(()).expect("signal start");
                    release_rx.lock().expect("gate").recv().expect("release");
                }),
                Box::new({
                    let log = Arc::clone(&log);
                    move |_: &mut SqPackReaderPool| log.lock().expect("log").push("background")
                }),
            ];
            pool.run_all_background(tasks);
        })
    };
    started_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("background task started on the only worker");

    // The only worker is blocked; the foreground caller must still finish its own batch.
    let fg_log = Arc::clone(&log);
    let foreground = pool.run_all(
        (0..3)
            .map(|_| {
                let log = Arc::clone(&fg_log);
                move |_: &mut _| log.lock().expect("log").push("foreground")
            })
            .collect(),
    );
    assert_eq!(foreground.len(), 3);
    assert_eq!(*log.lock().expect("log"), ["foreground"; 3]);

    release_tx.send(()).expect("release background");
    background.join().expect("background batch");
    assert_eq!(log.lock().expect("log").last(), Some(&"background"));
}
