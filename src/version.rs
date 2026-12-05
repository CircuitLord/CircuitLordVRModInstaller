use std::cmp::Ordering;

// semver-like comparison, a release sorts after its prereleases
pub fn is_newer(remote: &str, local: &str) -> bool {
    match parse(remote).cmp(&parse(local)) {
        Ordering::Equal => {}
        order => return order == Ordering::Greater,
    }
    match (prerelease(remote), prerelease(local)) {
        (None, local) => local.is_some(),
        (Some(_), None) => false,
        (Some(remote), Some(local)) => compare_prerelease(remote, local) == Ordering::Greater,
    }
}

// up to four numeric parts, anything unparsable is 0.0.0.0
fn parse(version: &str) -> [u32; 4] {
    let trimmed = version.trim().trim_start_matches(['v', 'V']);
    let core: String = trimmed.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut core = core.trim_matches('.').to_string();
    if !core.contains('.') {
        core.push_str(".0");
    }
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() > 4 {
        return [0; 4];
    }
    let mut result = [0; 4];
    for (index, part) in parts.iter().enumerate() {
        match part.parse::<i32>() {
            Ok(value) if value >= 0 => result[index] = value as u32,
            _ => return [0; 4],
        }
    }
    result
}

fn prerelease(version: &str) -> Option<&str> {
    let dash = version.find('-')?;
    let rest = &version[dash + 1..];
    Some(rest.find('+').map_or(rest, |end| &rest[..end]))
}

fn compare_prerelease(remote: &str, local: &str) -> Ordering {
    let remote_parts: Vec<&str> = remote.split('.').collect();
    let local_parts: Vec<&str> = local.split('.').collect();
    for (remote, local) in remote_parts.iter().zip(&local_parts) {
        if remote == local {
            continue;
        }
        return match (remote.parse::<i32>(), local.parse::<i32>()) {
            (Ok(r), Ok(l)) => r.cmp(&l),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => remote.to_lowercase().cmp(&local.to_lowercase()),
        };
    }
    remote_parts.len().cmp(&local_parts.len())
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_versions() {
        assert!(is_newer("1.2.6", "1.2.5"));
        assert!(!is_newer("1.2.5", "1.2.5"));
        assert!(is_newer("v2.1", "2.0.11"));
        assert!(is_newer("1.0.0", "1.0.0-beta"));
        assert!(!is_newer("1.0.0-beta", "1.0.0"));
        assert!(is_newer("1.0.0-beta.2", "1.0.0-beta.1"));
        assert!(is_newer("1.0.0-beta", "1.0.0-alpha"));
        assert!(is_newer("1.0.0-alpha", "1.0.0-1"));
        assert!(is_newer("1.2.0-mp.1", "1.1.9"));
        assert!(is_newer("1.0.0", ""));
    }
}
