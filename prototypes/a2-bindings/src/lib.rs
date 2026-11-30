use std::future::poll_fn;
use std::task::Poll;

pub trait ProbeCallback: Send + Sync {
    fn transform(&self, value: i32) -> i32;
}

#[derive(Debug)]
pub enum ProbeException {
    Rejected,
}

impl std::fmt::Display for ProbeException {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("negative probe input")
    }
}

impl std::error::Error for ProbeException {}

pub async fn run_probe(value: i32, callback: Box<dyn ProbeCallback>) -> Result<i32, ProbeException> {
    // Exercise a wake and a second poll without a timer or an executor dependency.
    let mut resumed = false;
    poll_fn(|context| {
        if resumed {
            Poll::Ready(())
        } else {
            resumed = true;
            context.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;

    if value < 0 {
        return Err(ProbeException::Rejected);
    }
    Ok(callback.transform(value))
}

uniffi::include_scaffolding!("a2_probe");
