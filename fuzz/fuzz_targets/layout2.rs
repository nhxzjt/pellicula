//! Any shape of a stream of format 2 (group size, parity, depth, number of data frames): the
//! plan is refused or answers every question without a panic, and the numbers agree: the frames
//! of the stream are the data frames and the parity and copy frames after them.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pellicula_format::layout2::Plan;

fuzz_target!(|data: &[u8]| {
    let Some((head, rest)) = data.split_first_chunk::<11>() else { return };
    let (k, m, depth) = (head[0], head[1], head[2]);
    let frames = u64::from_le_bytes([head[3], head[4], head[5], head[6], head[7], head[8], head[9], head[10]]);
    let Some(plan) = Plan::new(k, m, depth, frames % (1 << 40)) else { return };
    let total = plan.total_frames();
    assert!(total >= plan.data_frames());
    for b in rest.chunks(8).take(16) {
        let mut n = [0u8; 8];
        n[..b.len()].copy_from_slice(b);
        let n = u64::from_le_bytes(n);
        let _ = plan.locate_data(n % (plan.data_frames().saturating_add(2)));
        let _ = plan.role(n % (total.saturating_add(2)));
        if let Some(sb) = plan.superblock(n % plan.superblocks().saturating_add(2)) {
            for g in 0..plan.groups_in(0).min(4) {
                let _ = plan.group_data_len(&sb, g);
                let _ = plan.parity_seq(&sb, g, 0);
            }
        }
    }
});
