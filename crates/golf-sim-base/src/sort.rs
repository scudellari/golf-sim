//! The reference's `Array.sort_custom`: an introsort that is not stable, so items its order calls
//! equal come out in the order this exact algorithm leaves them. A port that sorts with ties must
//! use it to keep the reference's order.

const INTROSORT_THRESHOLD: usize = 16;

/// Sorts `items` so that no item is `less` than one before it, leaving equal items where the
/// reference's sort leaves them.
pub fn sort_custom<T: Clone>(items: &mut [T], less: impl Fn(&T, &T) -> bool) {
    let sorter = Sorter { less };
    let len = items.len();
    if len != 0 {
        sorter.introsort(items, 0, len, bitlog(len) * 2);
        sorter.final_insertion_sort(items, 0, len);
    }
}

fn bitlog(mut n: usize) -> usize {
    let mut k = 0;
    while n != 1 {
        n >>= 1;
        k += 1;
    }
    k
}

struct Sorter<F> {
    less: F,
}

impl<F> Sorter<F> {
    fn median_of_3<'t, T>(&self, a: &'t T, b: &'t T, c: &'t T) -> &'t T
    where
        F: Fn(&T, &T) -> bool,
    {
        let less = &self.less;
        if less(a, b) {
            if less(b, c) {
                b
            } else if less(a, c) {
                c
            } else {
                a
            }
        } else if less(a, c) {
            a
        } else if less(b, c) {
            c
        } else {
            b
        }
    }

    fn partitioner<T>(&self, items: &mut [T], mut first: usize, mut last: usize, pivot: &T) -> usize
    where
        F: Fn(&T, &T) -> bool,
    {
        loop {
            while (self.less)(&items[first], pivot) {
                first += 1;
            }
            last -= 1;
            while (self.less)(pivot, &items[last]) {
                last -= 1;
            }
            if first >= last {
                return first;
            }
            items.swap(first, last);
            first += 1;
        }
    }

    fn introsort<T: Clone>(&self, items: &mut [T], first: usize, mut last: usize, mut depth: usize)
    where
        F: Fn(&T, &T) -> bool,
    {
        while last - first > INTROSORT_THRESHOLD {
            if depth == 0 {
                self.partial_sort(items, first, last, last);
                return;
            }
            depth -= 1;
            let pivot = self
                .median_of_3(
                    &items[first],
                    &items[first + (last - first) / 2],
                    &items[last - 1],
                )
                .clone();
            let cut = self.partitioner(items, first, last, &pivot);
            self.introsort(items, cut, last, depth);
            last = cut;
        }
    }

    fn unguarded_linear_insert<T>(&self, items: &mut [T], mut last: usize, value: T)
    where
        F: Fn(&T, &T) -> bool,
    {
        let mut next = last - 1;
        while (self.less)(&value, &items[next]) {
            items.swap(last, next);
            last = next;
            next -= 1;
        }
        items[last] = value;
    }

    fn linear_insert<T: Clone>(&self, items: &mut [T], first: usize, last: usize)
    where
        F: Fn(&T, &T) -> bool,
    {
        let value = items[last].clone();
        if (self.less)(&value, &items[first]) {
            items[first..=last].rotate_right(1);
        } else {
            self.unguarded_linear_insert(items, last, value);
        }
    }

    fn insertion_sort<T: Clone>(&self, items: &mut [T], first: usize, last: usize)
    where
        F: Fn(&T, &T) -> bool,
    {
        for i in first + 1..last {
            self.linear_insert(items, first, i);
        }
    }

    fn final_insertion_sort<T: Clone>(&self, items: &mut [T], first: usize, last: usize)
    where
        F: Fn(&T, &T) -> bool,
    {
        if last - first > INTROSORT_THRESHOLD {
            self.insertion_sort(items, first, first + INTROSORT_THRESHOLD);
            for i in first + INTROSORT_THRESHOLD..last {
                let value = items[i].clone();
                self.unguarded_linear_insert(items, i, value);
            }
        } else {
            self.insertion_sort(items, first, last);
        }
    }

    fn push_heap<T>(&self, items: &mut [T], first: usize, mut hole: usize, top: usize, value: T)
    where
        F: Fn(&T, &T) -> bool,
    {
        while hole > top {
            let parent = (hole - 1) / 2;
            if !(self.less)(&items[first + parent], &value) {
                break;
            }
            items.swap(first + hole, first + parent);
            hole = parent;
        }
        items[first + hole] = value;
    }

    fn adjust_heap<T: Clone>(
        &self,
        items: &mut [T],
        first: usize,
        mut hole: usize,
        len: usize,
        value: T,
    ) where
        F: Fn(&T, &T) -> bool,
    {
        let top = hole;
        let mut second_child = 2 * hole + 2;
        while second_child < len {
            if (self.less)(
                &items[first + second_child],
                &items[first + second_child - 1],
            ) {
                second_child -= 1;
            }
            items[first + hole] = items[first + second_child].clone();
            hole = second_child;
            second_child = 2 * (second_child + 1);
        }
        if second_child == len {
            items[first + hole] = items[first + second_child - 1].clone();
            hole = second_child - 1;
        }
        self.push_heap(items, first, hole, top, value);
    }

    fn pop_heap_into<T: Clone>(
        &self,
        items: &mut [T],
        first: usize,
        last: usize,
        result: usize,
        value: T,
    ) where
        F: Fn(&T, &T) -> bool,
    {
        items[result] = items[first].clone();
        self.adjust_heap(items, first, 0, last - first, value);
    }

    fn partial_sort<T: Clone>(&self, items: &mut [T], first: usize, last: usize, middle: usize)
    where
        F: Fn(&T, &T) -> bool,
    {
        if middle - first >= 2 {
            let len = middle - first;
            let mut parent = (len - 2) / 2;
            loop {
                let value = items[first + parent].clone();
                self.adjust_heap(items, first, parent, len, value);
                if parent == 0 {
                    break;
                }
                parent -= 1;
            }
        }
        for i in middle..last {
            if (self.less)(&items[i], &items[first]) {
                let value = items[i].clone();
                self.pop_heap_into(items, first, middle, i, value);
            }
        }
        let mut end = middle;
        while end - first > 1 {
            let value = items[end - 1].clone();
            self.pop_heap_into(items, first, end - 1, end - 1, value);
            end -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tie-heavy arrays of 1 to 180 items sorted on their key alone. The reference's sort of the
    /// same arrays gives these ids in this order: a checksum of each case's ids weighted by
    /// position, summed weighted by case, is `REFERENCE_TOTAL`. No case runs out of partition
    /// depth, so the heap sort it falls back to is not compared.
    #[test]
    fn equal_keys_come_out_in_the_reference_order() {
        const REFERENCE_TOTAL: i64 = 759_384_937;
        const P: i64 = 1_000_000_007;
        let mut state: i64 = 12345;
        let mut total = 0;
        for c in 0..600_i64 {
            let n = 1 + c % 97 + (c / 97) * 13;
            let r = 1 + (c * 7) % 9;
            let mut items: Vec<(i64, i64)> = (0..n)
                .map(|i| {
                    state = (state * 1_103_515_245 + 12345) % 2_147_483_648;
                    let key = match c % 6 {
                        0 => state % r,
                        1 => i / r,
                        2 => (n - i) / r,
                        3 => i.min(n - 1 - i) % r,
                        4 => 0,
                        _ => i % r,
                    };
                    (key, i)
                })
                .collect();
            sort_custom(&mut items, |a, b| a.0 < b.0);
            assert!(items.windows(2).all(|pair| pair[0].0 <= pair[1].0));
            let sum = items.iter().enumerate().fold(0, |sum, (at, item)| {
                (sum + (at as i64 + 1) * (item.1 + 1)) % P
            });
            total = (total + sum * (c + 1)) % P;
        }
        assert_eq!(total, REFERENCE_TOTAL);
    }
}
