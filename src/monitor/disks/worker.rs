use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

use windows::Win32::System::Diagnostics::Debug::{SetThreadErrorMode, SEM_FAILCRITICALERRORS};

/// A lane accepts one request at a time, even when the driver never completes it.
pub(super) struct Worker<I, O> {
    request: SyncSender<I>,
    result: Receiver<Option<O>>,
    pub(super) active: Option<I>,
}

impl<I: Clone + Send + 'static, O: Send + 'static> Worker<I, O> {
    pub(super) fn spawn(
        name: &str,
        mut work: impl FnMut(&I, &mut dyn FnMut(O)) + Send + 'static,
    ) -> Option<Self> {
        let (request, requests) = mpsc::sync_channel(1);
        let (results, result) = mpsc::channel();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
                while let Ok(input) = requests.recv() {
                    work(&input, &mut |output| {
                        let _ = results.send(Some(output));
                    });
                    if results.send(None).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            request,
            result,
            active: None,
        })
    }

    pub(super) fn poll(&mut self, mut apply: impl FnMut(&I, O)) -> bool {
        loop {
            match self.result.try_recv() {
                Ok(Some(result)) => {
                    if let Some(input) = &self.active {
                        apply(input, result);
                    }
                }
                Ok(None) => self.active = None,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    pub(super) fn submit(&mut self, input: I) -> bool {
        if self.active.is_none() && self.request.try_send(input.clone()).is_ok() {
            self.active = Some(input);
            true
        } else {
            false
        }
    }
}

pub(super) struct Probes<I, O> {
    pub(super) lanes: Vec<Worker<I, O>>,
    name: &'static str,
    max_lanes: usize,
    work: fn(&I, &mut dyn FnMut(O)),
}

impl<I: Clone + Send + 'static, O: Send + 'static> Probes<I, O> {
    pub(super) fn new(
        name: &'static str,
        max_lanes: usize,
        work: fn(&I, &mut dyn FnMut(O)),
    ) -> Self {
        Self {
            lanes: Vec::new(),
            name,
            max_lanes,
            work,
        }
    }

    pub(super) fn poll(&mut self, mut apply: impl FnMut(&I, O)) {
        self.lanes.retain_mut(|worker| worker.poll(&mut apply));
    }

    pub(super) fn submit(&mut self, jobs: impl IntoIterator<Item = I>) -> Vec<I> {
        let mut jobs = jobs.into_iter();
        let mut submitted = Vec::new();
        for worker in self.lanes.iter_mut().filter(|w| w.active.is_none()) {
            let Some(job) = jobs.next() else {
                return submitted;
            };
            if worker.submit(job.clone()) {
                submitted.push(job);
            }
        }
        for job in jobs.take(self.max_lanes.saturating_sub(self.lanes.len())) {
            let Some(mut worker) = Worker::spawn(self.name, self.work) else {
                break;
            };
            if worker.submit(job.clone()) {
                submitted.push(job);
            }
            self.lanes.push(worker);
        }
        submitted
    }
}
