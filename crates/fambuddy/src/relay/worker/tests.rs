use super::*;
use tokio::sync::oneshot;
#[tokio::test]
async fn retirement_finishes_inflight_acknowledgement() {
    let (started, begun) = oneshot::channel();
    let (release, released) = oneshot::channel();
    let (acknowledge, acknowledged) = oneshot::channel();
    let (finished, done) = oneshot::channel();
    let worker = Worker::start(move |mut stop| async move {
        started.send(()).unwrap();
        released.await.unwrap();
        acknowledge.send(()).unwrap();
        stop.changed().await.ok();
        finished.send(()).unwrap();
    });
    begun.await.unwrap();
    drop(worker);
    release.send(()).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        acknowledged.await.unwrap();
        done.await.unwrap();
    })
    .await
    .unwrap();
}
