//! Small typo suggester shared by commands, flags and help.

pub fn nearest(input: &str, candidates: &[String]) -> Option<String> {
    let mut best: Option<(usize, &str)> = None;
    for candidate in candidates {
        let distance = edit_distance(input, candidate);
        let better = match best {
            Some((value, _)) => distance < value,
            None => true,
        };
        if better {
            best = Some((distance, candidate));
        }
    }
    best.and_then(|(distance, name)| (distance <= 3).then(|| name.to_string()))
}

pub fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (i, a) in left.iter().enumerate() {
        let mut current = vec![i + 1];
        for (j, b) in right.iter().enumerate() {
            let cost = usize::from(a != b);
            let value = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
            current.push(value);
        }
        previous = current;
    }
    previous[right.len()]
}
