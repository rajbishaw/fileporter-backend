//! Folder rules (conditions + action), stored as JSON.

use fp_core::dto::{Rule, RuleMatch, RuleSuggestion, RuleTrigger};
use fp_core::{ids, time, AppError};
use rusqlite::{params, OptionalExtension, Row};

use crate::{Store, StoreResult};

fn match_str(m: RuleMatch) -> &'static str {
    match m {
        RuleMatch::All => "all",
        RuleMatch::Any => "any",
    }
}

fn rule_from_row(r: &Row<'_>) -> rusqlite::Result<Option<Rule>> {
    let (id, name, enabled, cond, action): (String, String, bool, String, String) =
        (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
    let (match_mode, trigger, order): (String, String, i64) = (r.get(5)?, r.get(6)?, r.get(7)?);
    let (Ok(conditions), Ok(action)) = (serde_json::from_str(&cond), serde_json::from_str(&action))
    else {
        tracing::warn!(rule = %id, "skipping a rule that can't be read");
        return Ok(None);
    };
    // An unreadable trigger falls back to manual: the rule still works by hand.
    let trigger: RuleTrigger = serde_json::from_str(&trigger).unwrap_or_default();
    Ok(Some(Rule {
        id: Some(id),
        name,
        enabled,
        match_mode: if match_mode == "any" {
            RuleMatch::Any
        } else {
            RuleMatch::All
        },
        conditions,
        action,
        trigger,
        order: order.clamp(0, u32::MAX as i64) as u32,
    }))
}

/// `order` is the 1-based rank by position, so gaps in `position` (after a
/// delete) never show.
const COLS: &str = "id, name, enabled, conditions, action, match_mode, trigger_spec,
    (SELECT COUNT(*) FROM rules r2 WHERE r2.position < rules.position
        OR (r2.position = rules.position AND (r2.created_at < rules.created_at
            OR (r2.created_at = rules.created_at AND r2.id <= rules.id))))";

impl Store {
    /// Rules in the order they were created.
    pub fn rules_list(&self) -> StoreResult<Vec<Rule>> {
        let conn = self.read();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM rules ORDER BY position, created_at, id"
        ))?;
        let rows = stmt
            .query_map([], rule_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows.into_iter().flatten().collect())
    }

    pub fn rule_get(&self, id: &str) -> StoreResult<Option<Rule>> {
        Ok(self
            .read()
            .query_row(
                &format!("SELECT {COLS} FROM rules WHERE id = ?1"),
                params![id],
                rule_from_row,
            )
            .optional()?
            .flatten())
    }

    /// Create (no id) or update a rule. `Ok(Err)` if an update names an
    /// unknown rule.
    pub fn rule_save(&self, rule: &Rule) -> StoreResult<Result<Rule, AppError>> {
        let cond = serde_json::to_string(&rule.conditions).unwrap_or_else(|_| "[]".into());
        let action = serde_json::to_string(&rule.action).unwrap_or_else(|_| "{}".into());
        let trigger =
            serde_json::to_string(&rule.trigger).unwrap_or_else(|_| "{\"type\":\"manual\"}".into());
        let mode = match_str(rule.match_mode);
        let now = time::now();
        let conn = self.conn();
        let id = match &rule.id {
            Some(id) => {
                let n = conn.execute(
                    "UPDATE rules SET name = ?2, enabled = ?3, conditions = ?4, action = ?5, updated_at = ?6,
                            match_mode = ?7, trigger_spec = ?8
                     WHERE id = ?1",
                    params![id, rule.name, rule.enabled, cond, action, now, mode, trigger],
                )?;
                if n == 0 {
                    return Ok(Err(AppError::not_found("That rule no longer exists.")));
                }
                id.clone()
            }
            None => {
                let id = ids::new_id(ids::RULE);
                conn.execute(
                    "INSERT INTO rules(id, name, enabled, position, conditions, action, created_at, updated_at,
                                       match_mode, trigger_spec)
                     VALUES (?1, ?2, ?3, (SELECT COALESCE(MAX(position), 0) + 1 FROM rules), ?4, ?5, ?6, ?6, ?7, ?8)",
                    params![id, rule.name, rule.enabled, cond, action, now, mode, trigger],
                )?;
                id
            }
        };
        drop(conn);
        Ok(self
            .rule_get(&id)?
            .ok_or_else(|| AppError::not_found("That rule no longer exists.")))
    }

    /// Put every rule in this order. `Ok(Err)` unless `ids` names each rule
    /// exactly once.
    pub fn rules_reorder(&self, ids: &[String]) -> StoreResult<Result<Vec<Rule>, AppError>> {
        {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            let known: Vec<String> = {
                let mut stmt = tx.prepare("SELECT id FROM rules ORDER BY id")?;
                let rows = stmt
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            let mut wanted = ids.to_vec();
            wanted.sort();
            wanted.dedup();
            if wanted.len() != ids.len() || wanted != known {
                return Ok(Err(AppError::invalid_input(
                    "List every rule exactly once to change their order.",
                )));
            }
            for (i, id) in ids.iter().enumerate() {
                tx.execute(
                    "UPDATE rules SET position = ?2 WHERE id = ?1",
                    params![id, i as i64 + 1],
                )?;
            }
            tx.commit()?;
        }
        Ok(Ok(self.rules_list()?))
    }

    /// Store the latest automatic preview of a triggered rule in a folder,
    /// replacing the previous one. Returns the plan it replaced (to expire).
    pub fn rule_suggestion_put(
        &self,
        rule_id: &str,
        folder_id: &str,
        plan_id: &str,
        action_count: u32,
    ) -> StoreResult<Option<String>> {
        let conn = self.conn();
        let old: Option<String> = conn
            .query_row(
                "SELECT plan_id FROM rule_suggestions WHERE rule_id = ?1 AND folder_id = ?2",
                params![rule_id, folder_id],
                |r| r.get(0),
            )
            .optional()?;
        conn.execute(
            "INSERT INTO rule_suggestions(rule_id, folder_id, plan_id, action_count, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(rule_id, folder_id) DO UPDATE SET plan_id = excluded.plan_id,
                 action_count = excluded.action_count, created_at = excluded.created_at",
            params![rule_id, folder_id, plan_id, action_count, time::now()],
        )?;
        Ok(old.filter(|o| o != plan_id))
    }

    /// Forget a rule's suggestion for a folder (nothing left to tidy).
    /// Returns its plan ID.
    pub fn rule_suggestion_clear(
        &self,
        rule_id: &str,
        folder_id: &str,
    ) -> StoreResult<Option<String>> {
        let conn = self.conn();
        let old: Option<String> = conn
            .query_row(
                "SELECT plan_id FROM rule_suggestions WHERE rule_id = ?1 AND folder_id = ?2",
                params![rule_id, folder_id],
                |r| r.get(0),
            )
            .optional()?;
        conn.execute(
            "DELETE FROM rule_suggestions WHERE rule_id = ?1 AND folder_id = ?2",
            params![rule_id, folder_id],
        )?;
        Ok(old)
    }

    /// Pending suggestions whose plan is still open and unexpired, newest
    /// first. Stale rows (plan applied or expired, folder revoked) are
    /// removed on the way.
    pub fn rule_suggestions_list(&self) -> StoreResult<Vec<RuleSuggestion>> {
        let now = time::now();
        let conn = self.conn();
        conn.execute(
            "DELETE FROM rule_suggestions WHERE NOT EXISTS (
                 SELECT 1 FROM plans p WHERE p.id = rule_suggestions.plan_id
                   AND p.status = 'open' AND p.expires_at > ?1)
               OR NOT EXISTS (
                 SELECT 1 FROM granted_folders f WHERE f.id = rule_suggestions.folder_id
                   AND f.revoked_at IS NULL)",
            params![now],
        )?;
        let mut stmt = conn.prepare(
            "SELECT s.rule_id, r.name, s.folder_id, s.plan_id, s.action_count, s.created_at, p.expires_at
             FROM rule_suggestions s JOIN rules r ON r.id = s.rule_id JOIN plans p ON p.id = s.plan_id
             ORDER BY s.created_at DESC, s.rule_id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(RuleSuggestion {
                    rule_id: r.get(0)?,
                    rule_name: r.get(1)?,
                    folder_id: r.get(2)?,
                    plan_id: r.get(3)?,
                    action_count: r.get(4)?,
                    created_at: r.get(5)?,
                    expires_at: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn rule_delete(&self, id: &str) -> StoreResult<bool> {
        Ok(self
            .conn()
            .execute("DELETE FROM rules WHERE id = ?1", params![id])?
            == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fp_core::dto::{RuleAction, RuleCondition};

    #[test]
    fn create_update_list_delete() {
        let s = Store::open_in_memory().unwrap();
        let r = Rule {
            id: None,
            name: "Screenshots".into(),
            enabled: true,
            conditions: vec![RuleCondition::NameStartsWith {
                values: vec!["Screenshot".into()],
            }],
            action: RuleAction::Rename {
                pattern: "{date} {name}".into(),
            },
            match_mode: RuleMatch::Any,
            trigger: RuleTrigger::Daily {
                time: "09:30".into(),
            },
            order: 0,
        };
        let saved = s.rule_save(&r).unwrap().unwrap();
        let id = saved.id.clone().unwrap();
        let second = s
            .rule_save(&Rule {
                name: "B".into(),
                ..r.clone()
            })
            .unwrap()
            .unwrap();
        assert_eq!(s.rules_list().unwrap().len(), 2);
        assert_eq!(saved.order, 1);
        assert_eq!(second.order, 2);
        assert_eq!(saved.match_mode, RuleMatch::Any);
        assert_eq!(
            saved.trigger,
            RuleTrigger::Daily {
                time: "09:30".into()
            }
        );
        s.rule_save(&Rule {
            enabled: false,
            ..saved.clone()
        })
        .unwrap()
        .unwrap();
        assert!(!s.rule_get(&id).unwrap().unwrap().enabled);
        assert_eq!(
            s.rules_list().unwrap()[0].id,
            saved.id,
            "kept in creation order"
        );
        assert!(s
            .rule_save(&Rule {
                id: Some("rule-x".into()),
                ..r
            })
            .unwrap()
            .is_err());
        let second_id = second.id.clone().unwrap();
        assert!(s
            .rules_reorder(std::slice::from_ref(&second_id))
            .unwrap()
            .is_err());
        assert!(s
            .rules_reorder(&[second_id.clone(), second_id.clone()])
            .unwrap()
            .is_err());
        let reordered = s
            .rules_reorder(&[second_id.clone(), id.clone()])
            .unwrap()
            .unwrap();
        assert_eq!(reordered[0].id.as_deref(), Some(second_id.as_str()));
        assert_eq!(reordered[0].order, 1);
        assert_eq!(reordered[1].order, 2);
        assert!(s.rule_delete(second.id.as_deref().unwrap()).unwrap());
        assert_eq!(
            s.rules_list().unwrap()[0].order,
            1,
            "no gaps after a delete"
        );
        assert!(!s.rule_delete("rule-x").unwrap());
        assert_eq!(s.rules_list().unwrap().len(), 1);
    }
}
