//! Personal study planning, separate from commercial service entitlement.
//! Calendar arithmetic and daily queue allowances are shared by every entrance.
use crate::fsrs::{DailyQuota, MS_PER_DAY};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyLimits {
    pub new_per_day: Option<u32>,
    pub review_per_day: Option<u32>,
}
impl StudyLimits {
    pub fn quota(self) -> DailyQuota {
        DailyQuota {
            new_per_day: self.new_per_day.unwrap_or(u32::MAX),
            review_per_day: self.review_per_day.unwrap_or(u32::MAX),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyStudyUsage {
    pub new_cards: u32,
    pub review_cards: u32,
}
impl DailyStudyUsage {
    pub fn remaining(self, quota: DailyQuota) -> DailyQuota {
        DailyQuota {
            new_per_day: quota.new_per_day.saturating_sub(self.new_cards),
            review_per_day: quota.review_per_day.saturating_sub(self.review_cards),
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct StudyAdmission {
    pub day_id: i64,
    pub is_new: bool,
}

/// The host supplies its current UTC offset; no OS clock or timezone IO in core.
/// DST offset changes preserve the same local calendar date's usage bucket.
pub fn study_day_id(now_ms: i64, utc_offset_minutes: i16) -> Result<i64, &'static str> {
    if !(0..=253_402_214_400_000).contains(&now_ms) || !(-840..=840).contains(&utc_offset_minutes) {
        return Err("invalid study clock or UTC offset");
    }
    Ok((now_ms + i64::from(utc_offset_minutes) * 60_000).div_euclid(MS_PER_DAY))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_midnight_and_offset_changes_use_calendar_days_without_io() {
        let day = 100 * MS_PER_DAY;
        assert_eq!(study_day_id(day + 14 * 3_600_000 - 1, 600).unwrap(), 100);
        assert_eq!(study_day_id(day + 14 * 3_600_000, 600).unwrap(), 101);
        assert_eq!(study_day_id(day + 2 * 3_600_000, -300).unwrap(), 99);
        assert_eq!(study_day_id(day + 12 * 3_600_000, -300).unwrap(), 100);
        assert_eq!(study_day_id(day + 12 * 3_600_000, -240).unwrap(), 100);
        assert!(study_day_id(0, 841).is_err());
    }
    #[test]
    fn daily_arrangements_preserve_deferred_cards_and_saturate_after_manual_study() {
        let usage = DailyStudyUsage {
            new_cards: 4,
            review_cards: 7,
        };
        assert_eq!(
            usage.remaining(DailyQuota {
                new_per_day: 3,
                review_per_day: 10
            }),
            DailyQuota {
                new_per_day: 0,
                review_per_day: 3
            }
        );
        assert_eq!(StudyLimits::default().quota().new_per_day, u32::MAX);
    }
}
