//! The list of what people know better than the rules, `edits.txt`: a line for each, with a verb, a place or the number of a lake in the book, more
//! values, and after two spaces why.

#[derive(Clone)] pub struct Edit { pub verb: String, pub words: Vec<String> }
impl Edit {
    pub fn number(&self, k: usize) -> f64 { self.words[k].parse().unwrap_or_else(|_| panic!("edits.txt: {} {} is no number", self.verb, self.words.join(" "))) }
    /// The line without its reason.
    pub fn line(&self) -> String { [&self.verb].into_iter().chain(&self.words).cloned().collect::<Vec<_>>().join(" ") }
    pub fn numbers(&self) -> Vec<f64> { (0..self.words.len()).map(|k| self.number(k)).collect() }
}
pub fn parsed(text: &str) -> Vec<Edit> {
    text.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| {
        let mut words = l.split("  ").next().unwrap().split(' ').map(String::from);
        Edit { verb: words.next().unwrap(), words: words.collect() }
    }).collect()
}
pub fn read(root: &str) -> Vec<Edit> { parsed(&std::fs::read_to_string(format!("{root}/earth/edits.txt")).expect("earth/edits.txt")) }
/// Those with a verb, in the order of the list.
pub fn of<'a>(all: &'a [Edit], verb: &'a str) -> impl Iterator<Item = &'a Edit> { all.iter().filter(move |e| e.verb == verb) }
