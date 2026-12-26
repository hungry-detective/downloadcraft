//! A place for each site's files: after three downloads from one site saved
//! in the same folder by hand, the app offers to do that by itself. A "yes"
//! becomes a site rule (Settings → Site rules), where it can be changed.

use crate::model::{SiteRule, config_dir, rule_host, save_site_rules, site_rules};
use std::collections::BTreeMap;

/// The same choice this many times in a row is a habit.
const HABIT: usize = 3;

#[derive(Default, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Site {
    /// The latest choices: (folder, quality).
    last: Vec<(String, String)>,
    /// The user was asked, or has a rule: not again.
    #[serde(default)]
    asked: bool,
    #[serde(default)]
    refused: bool,
}

type Book = BTreeMap<String, Site>;

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub site: String,
    pub folder: String,
    pub quality: String,
}

fn path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("places.json"))
}

fn load() -> Book {
    path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save(b: &Book) {
    if let (Some(p), Ok(j)) = (path(), serde_json::to_string(b)) {
        let _ = crate::model::atomic_write(&p, j.as_bytes());
    }
}

/// The site a download belongs to: the page it was on, not the server that
/// keeps the file.
fn site_for(url: &str, page: &str) -> String {
    let h = rule_host(if page.starts_with("http") { page } else { url });
    h.trim_start_matches("www.").trim_start_matches("m.").to_string()
}

fn habit(site: &str, s: &Site) -> Option<Offer> {
    let (folder, quality) = s.last.first()?;
    let all = s.last.len() >= HABIT && !folder.is_empty() && s.last.iter().all(|(f, _)| f == folder);
    all.then(|| Offer {
        site: site.to_string(),
        folder: folder.clone(),
        quality: if s.last.iter().all(|(_, q)| q == quality) { quality.clone() } else { String::new() },
    })
}

/// Notes one choice; an offer when it became a habit just now. `folder` is
/// empty when the file went where it goes by itself.
fn note(book: &mut Book, site: &str, folder: &str, quality: &str) -> Option<Offer> {
    if site.is_empty() {
        return None;
    }
    let s = book.entry(site.to_string()).or_default();
    s.last.insert(0, (folder.to_string(), quality.to_string()));
    s.last.truncate(HABIT);
    if s.asked {
        return None;
    }
    let offer = habit(site, s)?;
    s.asked = true;
    Some(offer)
}

/// A download was added by hand: into `folder`, or where it goes by itself
/// (`own` false).
pub fn chose(url: &str, page: &str, folder: &str, own: bool, quality: &str) -> Option<Offer> {
    let site = site_for(url, page);
    if crate::model::site_rule(&format!("https://{site}/")).is_some_and(|r| !r.folder.is_empty()) {
        return None;
    }
    let quality = crate::engine::split_part(quality).0;
    let mut b = load();
    let offer = note(&mut b, &site, if own { folder } else { "" }, quality.trim());
    // A few hundred sites at most: the ones asked about stay.
    if b.len() > 400 {
        b.retain(|k, s| s.asked || *k == site);
    }
    save(&b);
    offer
}

/// Offers not answered yet (shown above the site rules).
pub fn offers() -> Vec<Offer> {
    let rules = site_rules();
    load().iter().filter(|(k, s)| s.asked && !s.refused && !rules.iter().any(|r| rule_host(&r.host) == **k && !r.folder.is_empty())).filter_map(|(k, s)| habit(k, s)).collect()
}

/// The answer: a rule, or never ask about this site again.
pub fn answer(o: &Offer, yes: bool) {
    if yes {
        let mut rules = site_rules();
        match rules.iter_mut().find(|r| rule_host(&r.host) == o.site) {
            Some(r) => (r.folder, r.quality) = (o.folder.clone(), o.quality.clone()),
            None => rules.push(SiteRule { host: o.site.clone(), folder: o.folder.clone(), quality: o.quality.clone(), ..Default::default() }),
        }
        save_site_rules(&rules);
    } else {
        let mut b = load();
        if let Some(s) = b.get_mut(&o.site) {
            s.refused = true;
        }
        save(&b);
    }
}

/// What a site's rule says about folder and quality (the page's site first,
/// then the file's server).
pub fn rule(url: &str, page: &str) -> Option<SiteRule> {
    let rules = site_rules();
    let says = |u: &str| crate::model::site_rule_in(&rules, u).filter(|r| !r.folder.trim().is_empty() || !r.quality.is_empty());
    says(page).or_else(|| says(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_times_the_same_folder_is_offered_once() {
        let mut b = Book::new();
        assert_eq!(note(&mut b, "a.com", "D:/x", "720p"), None);
        assert_eq!(note(&mut b, "a.com", "D:/x", "720p"), None);
        assert_eq!(note(&mut b, "b.com", "D:/x", "720p"), None);
        let o = note(&mut b, "a.com", "D:/x", "720p").unwrap();
        assert_eq!((o.site.as_str(), o.folder.as_str(), o.quality.as_str()), ("a.com", "D:/x", "720p"));
        assert_eq!(note(&mut b, "a.com", "D:/x", "720p"), None);
    }

    #[test]
    fn another_folder_or_the_normal_one_starts_again() {
        let mut b = Book::new();
        for f in ["D:/x", "D:/x", "", "D:/x", "D:/x"] {
            assert_eq!(note(&mut b, "a.com", f, ""), None);
        }
        // Different qualities: the folder alone.
        assert_eq!(note(&mut b, "a.com", "D:/x", "1080p").map(|o| o.quality), Some(String::new()));
        assert_eq!(site_for("https://cdn7.host.net/f.mp4", "https://www.film.org/w/1"), "film.org");
    }
}
