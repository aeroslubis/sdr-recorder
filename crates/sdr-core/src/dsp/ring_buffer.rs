//! Circular pre-roll audio sample buffer storing 16-bit mono PCM samples.

use std::collections::VecDeque;

/// Fixed-capacity FIFO circular buffer holding recent `i16` audio samples for squelch pre-roll.
#[derive(Debug, Clone)]
pub struct AudioRingBuffer {
    capacity: usize,
    buf: VecDeque<i16>,
}

impl AudioRingBuffer {
    /// Create a ring buffer holding up to `capacity_samples` `i16` samples.
    pub fn new(capacity_samples: usize) -> Self {
        Self {
            capacity: capacity_samples,
            buf: VecDeque::with_capacity(capacity_samples),
        }
    }

    /// Create a ring buffer sized to hold `duration_ms` milliseconds at `sample_rate` Hz.
    pub fn from_duration_ms(duration_ms: u32, sample_rate: u32) -> Self {
        Self::new(samples_for_ms(duration_ms, sample_rate))
    }

    /// Return the configured sample capacity.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Return the number of samples currently stored.
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// Return `true` when no samples are buffered.
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Append `samples`, evicting the oldest samples when `capacity` is exceeded.
    pub fn write(&mut self, samples: &[i16]) {
        if self.capacity == 0 || samples.is_empty() {
            return;
        }
        if samples.len() >= self.capacity {
            self.buf.clear();
            let tail_start = samples.len() - self.capacity;
            self.buf.extend(samples[tail_start..].iter().copied());
            return;
        }

        let overflow = (self.buf.len() + samples.len()).saturating_sub(self.capacity);
        if overflow > 0 {
            self.buf.drain(..overflow);
        }
        self.buf.extend(samples.iter().copied());
    }

    /// Return a FIFO copy of all currently buffered samples without clearing.
    pub fn read_all(&self) -> Vec<i16> {
        self.buf.iter().copied().collect()
    }

    /// Drain and return all currently buffered samples in FIFO order.
    pub fn take_all(&mut self) -> Vec<i16> {
        self.buf.drain(..).collect()
    }

    /// Remove all buffered samples.
    pub fn clear(&mut self) {
        self.buf.clear();
    }

    /// Resize buffer capacity, preserving the most recent samples that fit.
    pub fn resize(&mut self, new_capacity: usize) {
        self.capacity = new_capacity;
        let overflow = self.buf.len().saturating_sub(new_capacity);
        if overflow > 0 {
            self.buf.drain(..overflow);
        }
    }
}

/// Convert a millisecond duration into a sample count at `sample_rate` Hz.
pub(crate) fn samples_for_ms(duration_ms: u32, sample_rate: u32) -> usize {
    ((duration_ms as u64 * sample_rate as u64) / 1000) as usize
}
