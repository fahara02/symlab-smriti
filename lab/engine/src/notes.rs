//! What the page hears: notes about facts, wishes and fates, and the journal's records. The
//! page puts them into words; here they are only kinds, numbers and places.

use crate::json::Json;

/// One thing that happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub seq: u64,
    pub at: u64,
    pub kind: &'static str,
    pub name: &'static str,
    pub keepsake: u64,
    pub place: Option<usize>,
    pub from: Option<usize>,
}

impl Note {
    pub fn new(kind: &'static str) -> Note {
        Note {
            seq: 0,
            at: 0,
            kind,
            name: "",
            keepsake: 0,
            place: None,
            from: None,
        }
    }

    pub fn keepsake(mut self, n: u64) -> Note {
        self.keepsake = n;
        self
    }

    pub fn at_place(mut self, place: Option<usize>) -> Note {
        self.place = place;
        self
    }

    pub fn coming_from(mut self, place: Option<usize>) -> Note {
        self.from = place;
        self
    }

    pub fn named(mut self, name: &'static str) -> Note {
        self.name = name;
        self
    }

    pub fn numbered(mut self, seq: u64, at: u64) -> Note {
        self.seq = seq;
        self.at = at;
        self
    }

    pub fn write(&self, out: &mut Json) {
        out.open_object();
        out.key("seq").number(self.seq);
        out.key("at").number(self.at);
        out.key("kind").text(self.kind);
        if !self.name.is_empty() {
            out.key("name").text(self.name);
        }
        if self.keepsake > 0 {
            out.key("n").number(self.keepsake);
        }
        if let Some(place) = self.place {
            out.key("place").number(place as u64);
        }
        if let Some(from) = self.from {
            out.key("from").number(from as u64);
        }
        out.close_object();
    }
}

/// One committed journal record, with the facts the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub number: u64,
    pub at: u64,
    pub facts: Vec<Note>,
}

impl Record {
    pub fn new(number: u64, at: u64) -> Record {
        Record {
            number,
            at,
            facts: Vec::new(),
        }
    }

    pub fn write(&self, out: &mut Json) {
        out.open_object();
        out.key("no").number(self.number);
        out.key("at").number(self.at);
        out.key("facts").open_list();
        for fact in &self.facts {
            fact.write(out);
        }
        out.close_list();
        out.close_object();
    }
}
