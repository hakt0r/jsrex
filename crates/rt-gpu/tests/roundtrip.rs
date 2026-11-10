use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use rt_gpu::{Gpu, MapMode, PowerPreference};

const COPY_DST: u32 = 8;
const MAP_READ: u32 = 1;

#[test]
fn a_written_buffer_reads_back_the_same_bytes() {
    let gpu = Gpu::new();
    let Some(adapter) = block_on(gpu.request_adapter(PowerPreference::Default)).expect("adapter")
    else {
        eprintln!("rt-gpu: no adapter available, skipping buffer round-trip");
        return;
    };
    let device = block_on(adapter.request_device(&[], Default::default())).expect("device");

    let written = 1.0f32.to_le_bytes();
    let buffer = device
        .create_buffer(16, COPY_DST | MAP_READ, false)
        .expect("buffer");
    device.write_buffer(&buffer, 0, &written);
    device.submit(Vec::new());

    block_on(device.map_buffer(&buffer, MapMode::Read, 0, None)).expect("map");
    let bytes = device.mapped_range(&buffer, 0, None).expect("mapped range");
    assert_eq!(&bytes[..4], &written);

    device.unmap(&buffer);
    buffer.destroy();
}

fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let mut future = std::pin::pin!(future);
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::park();
    }
}
