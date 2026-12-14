use std::collections::HashSet;

use rusqlite::params;
use rytm_core::HiddenRecommendation;

use super::{LibraryDb, Result};

impl LibraryDb {
    pub fn hidden_recommendations(&self) -> Result<Vec<HiddenRecommendation>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT track_id, title, artist FROM hidden_recommendations ORDER BY seq DESC",
            )?;
            Ok(stmt
                .query_map([], |row| {
                    Ok(HiddenRecommendation {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        artist: row.get(2)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn hidden_recommendation_ids(&self) -> Result<HashSet<String>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare("SELECT track_id FROM hidden_recommendations")?;
            Ok(stmt
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn set_recommendation_hidden(
        &self,
        track: &HiddenRecommendation,
        hidden: bool,
    ) -> Result<bool> {
        let conn = self.conn.lock();
        let changed = if hidden {
            conn.execute(
                "INSERT INTO hidden_recommendations(track_id, title, artist)
                 VALUES (?1, ?2, ?3) ON CONFLICT(track_id) DO NOTHING",
                params![track.id, track.title, track.artist],
            )?
        } else {
            conn.execute(
                "DELETE FROM hidden_recommendations WHERE track_id = ?1",
                params![track.id],
            )?
        };
        Ok(changed != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str) -> HiddenRecommendation {
        HiddenRecommendation {
            id: id.into(),
            title: "朝の歌".into(),
            artist: "なぎ".into(),
        }
    }

    #[test]
    fn same_title_distinct_ids_survive_restart_and_individual_undo() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.db");
        let a = item("aBc");
        let b = item("abc");
        {
            let db = LibraryDb::open(&path)?;
            assert!(db.set_recommendation_hidden(&a, true)?);
            assert!(db.set_recommendation_hidden(&b, true)?);
            assert!(!db.set_recommendation_hidden(&a, true)?);
        }
        let db = LibraryDb::open(&path)?;
        assert_eq!(db.hidden_recommendations()?, [b.clone(), a.clone()]);
        assert!(db.set_recommendation_hidden(&a, false)?);
        assert!(!db.set_recommendation_hidden(&a, false)?);
        assert_eq!(
            db.hidden_recommendation_ids()?,
            HashSet::from([b.id.clone()])
        );
        drop(db);
        assert_eq!(LibraryDb::open(&path)?.hidden_recommendations()?, [b]);
        Ok(())
    }

    #[test]
    fn duplicate_requests_do_not_toggle_the_preference() -> Result<()> {
        let db = LibraryDb::open_in_memory()?;
        let jobs: Vec<_> = (0..8)
            .map(|_| {
                let db = db.clone();
                std::thread::spawn(move || db.set_recommendation_hidden(&item("song"), true))
            })
            .collect();
        let mut changed = 0;
        for job in jobs {
            changed += usize::from(job.join().unwrap()?);
        }
        assert_eq!(changed, 1);
        assert_eq!(db.hidden_recommendations()?, [item("song")]);
        Ok(())
    }
}
