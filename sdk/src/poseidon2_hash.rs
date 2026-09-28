#[cfg(target_os = "zkvm")]
use crate::syscall_poseidon2_permute;

/// The KoalaBear prime, `2^31 - 2^24 + 1`. Pico proves the permute syscall over KoalaBear, and the
/// syscall rejects any state word at or above it, so every word this hasher hands over is reduced.
pub const KOALABEAR_P: u32 = 0x7f00_0001;

/// A Poseidon2 state as the permute syscall reads and writes it.
///
/// Pico's memory is 8-byte granular and the syscall rejects a pointer that is not 8-byte aligned.
/// A bare `[u32; 16]` is only aligned to 4, so a stack local can land on either side of that;
/// carrying the alignment in the type makes the unaligned case unrepresentable. The layout is
/// `pico_patch_libs::Poseidon2State`'s.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Poseidon2State(pub [u32; 16]);

const _: () = assert!(core::mem::size_of::<Poseidon2State>() == 64);
const _: () = assert!(core::mem::align_of::<Poseidon2State>() == 8);

/// `a + b` over KoalaBear.
///
/// The state used to be summed as plain `u32`, which worked while the syscall reduced every word
/// itself. It no longer does, and a Merkle node's sum of two field elements lands at or above `p`
/// about half the time. Reducing here hands the permutation the same input it saw then, whenever
/// the `u32` sum did not wrap. Both operands are reduced first, so the sum stays below `2p < 2^32`.
fn add(a: u32, b: u32) -> u32 {
    let sum = a % KOALABEAR_P + b % KOALABEAR_P;
    if sum >= KOALABEAR_P {
        sum - KOALABEAR_P
    } else {
        sum
    }
}

/// The permutation of `state`. Off the zkVM there is no syscall to call, and this returns the
/// all-zero state, as the hasher always has.
#[cfg_attr(not(target_os = "zkvm"), allow(unused_variables))]
fn permuted(state: &Poseidon2State) -> Poseidon2State {
    #[allow(unused_mut)]
    let mut ret = Poseidon2State::default();
    #[cfg(target_os = "zkvm")]
    unsafe {
        syscall_poseidon2_permute(state, &mut ret);
    }
    ret
}

/// A stateful hasher for Poseidon2.
#[derive(Default)]
pub struct Poseidon2<const OUT: usize> {
    state: Poseidon2State, // Poseidon2 works with a 16-element state.
    buffer_count: usize,   // Number of elements currently buffered.
}

impl<const OUT: usize> Poseidon2<OUT> {
    /// Creates a new Poseidon2 hasher with an empty state.
    pub fn new() -> Self {
        Self {
            state: Poseidon2State::default(),
            buffer_count: 0,
        }
    }

    /// Updates the hasher state with a new input element.
    pub fn update(&mut self, input: u32) {
        // Buffer the input directly into the state.
        let slot = &mut self.state.0[self.buffer_count];
        *slot = add(*slot, input);
        self.buffer_count += 1;

        // If the buffer is full (15 elements), absorb and reset the buffer count.
        if self.buffer_count == 15 {
            self.permute();
            self.buffer_count = 0;
            // println!(">> permute round state: {:?}", self.state);
        }
    }

    /// Finalizes the hashing process and returns the resulting hash.
    pub fn finalize(mut self) -> [u32; OUT] {
        // Pad remaining elements.
        if self.buffer_count > 0 {
            let slot = &mut self.state.0[self.buffer_count];
            *slot = add(*slot, 1); // Padding with `1`.
        } else {
            self.state.0[0] = add(self.state.0[0], 1); // If empty, pad the first element.
        }
        self.permute(); // Apply the final permutation.

        self.state.0[0..OUT].try_into().unwrap()
    }

    /// Computes the Poseidon2 permutation on the state.
    fn permute(&mut self) {
        self.state = permuted(&self.state);
    }

    /// A convenience function to hash two elements.
    pub fn hash_two(x: u32, y: u32) -> [u32; OUT] {
        let mut state = Poseidon2State::default();
        state.0[0] = add(0, x);
        state.0[1] = add(0, y);
        permuted(&state).0[0..OUT].try_into().unwrap()
    }

    /// A convenience function to hash a single element.
    pub fn hash_single(x: u32) -> [u32; OUT] {
        let mut state = Poseidon2State::default();
        state.0[0] = add(0, x);
        permuted(&state).0[0..OUT].try_into().unwrap()
    }

    /// A convenience function to hash multiple elements.
    pub fn hash(inputs: &[u32]) -> [u32; OUT] {
        let mut hasher = Poseidon2::new();
        for &input in inputs {
            hasher.update(input);
        }
        hasher.finalize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: u32 = KOALABEAR_P;

    /// Every sum is a canonical word, whatever the operands, so the syscall accepts it.
    #[test]
    fn sums_stay_below_p() {
        for (a, b) in [
            (0, 0),
            (P - 1, 1),
            (P - 1, P - 1),
            (P, P),
            (u32::MAX, u32::MAX),
        ] {
            assert!(
                add(a, b) < P,
                "add({a}, {b}) = {} is not canonical",
                add(a, b)
            );
        }
    }

    /// Where the old `u32` sum did not wrap, the reduced sum is what the syscall used to make of it.
    #[test]
    fn a_sum_that_did_not_wrap_reduces_as_the_syscall_used_to() {
        for (a, b) in [
            (123, 456),
            (P - 1, 1),
            (P / 2 + 7, P / 2 + 9),
            (P - 1, P - 1),
        ] {
            assert_eq!(add(a, b), (a + b) % P);
        }
    }
}
