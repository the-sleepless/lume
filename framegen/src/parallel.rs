use std::num::NonZeroUsize;
use std::thread;

/// Splits `data` into rows of `length` items and fills them on every core.
pub fn rows<T: Send>(data: &mut [T], length: usize, fill: impl Fn(usize, &mut [T]) + Sync) {
    if data.is_empty() {
        return;
    }
    let threads = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let band = data.len().div_ceil(length).div_ceil(threads).max(1);
    let fill = &fill;
    thread::scope(|scope| {
        let mut bands = data.chunks_mut(band * length).enumerate();
        let own = bands.next();
        let work = move |(index, rows): (usize, &mut [T])| {
            for (row, items) in rows.chunks_mut(length).enumerate() {
                fill(index * band + row, items);
            }
        };
        for part in bands {
            scope.spawn(move || work(part));
        }
        own.map(work);
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_row_gets_its_index() {
        for count in [1, 3, 4, 5, 90] {
            let mut data = vec![usize::MAX; count * 7];
            super::rows(&mut data, 7, |row, items| items.fill(row));
            assert!(data.iter().enumerate().all(|(i, &row)| row == i / 7));
        }
    }
}
