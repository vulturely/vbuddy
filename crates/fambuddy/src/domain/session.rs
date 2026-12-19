//! How long a paired parent app stays signed in to the hub.
//!
//! The session a parent gets from `pair_phone` used to be a fixed 12 hours with
//! no way to extend it: twice a day the app's token lapsed, the app discarded
//! it, and the FamBuddy vanished from the family's device list until a parent
//! walked to the device and typed a fresh pairing code. Nothing about that
//! served the family - the parent was using the app at the moment it stopped
//! working.
//!
//! So the window is an *idle* timeout instead. Every parent command renews the
//! session, which keeps an app in regular use signed in, while an app nobody has
//! opened for a whole window still lapses and has to be paired again. Only the
//! parent command path renews; media signalling, homework drafts and the remote
//! enrolment calls authenticate without touching the window, so an app whose only
//! traffic is those would still lapse. In practice a watching app lists the
//! household every few seconds, and that is a parent command.
//!
//! The window is thirty days, not the twelve hours it used to be, because this
//! session only works on the home network. A family away for a week cannot reach
//! the FamBuddy to keep it alive, so a short window just moves the same failure to
//! the day they come home, with every phone to pair again at once. Away from home
//! the app holds a separate endpoint grant, which has no window of its own and
//! which a parent revokes together with the pairing.
//!
//! The length has a price, and it is a phone the family no longer has. One lost or
//! replaced keeps parent authority on the home network until its window runs out -
//! thirty idle days rather than twelve hours. A parent ends that one session with
//! `ParentCommand::RevokePhone` from another phone, or `fambuddy-hub revoke-phone
//! <id>` at the device, after `ListPhones` or `fambuddy-hub list-phones` shows which
//! phone is which. `revoke-phones`, which signs out every phone and grant in the
//! family, is for starting over rather than for one lost phone.

/// How many live sessions one family holds at once.
///
/// A household has a handful of phones, and a session it no longer uses is not free:
/// it holds the relay channels enrolled under it until it lapses, and
/// `remote_channels` is capped at eight for the household. A thirty-day window makes
/// that matter, because a phone reinstalling the app pairs again without signing the
/// old session out - the hub cannot tell a reinstall from a new phone - and the
/// abandoned session then sits on its channel for a month. Eight is the same number
/// the channels themselves allow, so a family cannot be locked out of away-from-home
/// access by sessions it has forgotten about.
pub const MAX_SESSIONS: usize = 8;

/// How many of a family's `live` sessions must give way for one more pairing.
///
/// Zero while the family is under the cap. More than one only for a database that
/// was already over it, which is every database paired before the cap existed.
#[must_use]
pub const fn crowded_out(live: usize) -> usize {
    live.saturating_add(1).saturating_sub(MAX_SESSIONS)
}

/// How long a session stays valid after the parent's last command.
pub const LIFETIME_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Renewing on literally every command would write to the database on each one
/// for no benefit, so a session is only extended once it has spent this much of
/// its life. The parent still has `LIFETIME_MS - RENEW_AFTER_MS` of slack.
const RENEW_AFTER_MS: i64 = LIFETIME_MS / 4;

/// When `expires` should become, for a session seen at `now`; `None` to leave it
/// alone.
///
/// A session that has already lapsed is never renewed here - authentication
/// rejects it first, and reviving an expired token would defeat the timeout.
/// An expiry further out than a full lifetime is left alone too: it cannot have
/// come from this rule, and shortening it would sign a parent out early.
#[must_use]
pub fn renewal(expires: i64, now: i64) -> Option<i64> {
    if expires <= now || expires > now.saturating_add(LIFETIME_MS) {
        return None;
    }
    let remaining = expires - now;
    (remaining <= LIFETIME_MS - RENEW_AFTER_MS).then_some(now.saturating_add(LIFETIME_MS))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn a_session_in_regular_use_is_extended_to_a_full_lifetime() {
        // Half the window left: well past the quarter that earns a renewal.
        let expires = NOW + LIFETIME_MS / 2;
        assert_eq!(renewal(expires, NOW), Some(NOW + LIFETIME_MS));
    }

    #[test]
    fn a_session_renewed_moments_ago_is_left_alone() {
        // Writing on every command would cost a database write per request.
        assert_eq!(renewal(NOW + LIFETIME_MS, NOW), None);
        assert_eq!(renewal(NOW + LIFETIME_MS - RENEW_AFTER_MS + 1, NOW), None);
    }

    #[test]
    fn the_renewal_threshold_is_the_boundary_itself() {
        assert_eq!(
            renewal(NOW + LIFETIME_MS - RENEW_AFTER_MS, NOW),
            Some(NOW + LIFETIME_MS)
        );
    }

    #[test]
    fn an_expired_session_is_not_revived() {
        // The idle timeout only means anything if lapsing is final.
        assert_eq!(renewal(NOW, NOW), None);
        assert_eq!(renewal(NOW - 1, NOW), None);
        assert_eq!(renewal(NOW - LIFETIME_MS, NOW), None);
    }

    #[test]
    fn an_expiry_beyond_one_lifetime_is_never_shortened() {
        // A clock that jumped backwards, or a longer lease issued elsewhere:
        // either way, signing the parent out early is the wrong answer.
        assert_eq!(renewal(NOW + LIFETIME_MS + 1, NOW), None);
        assert_eq!(renewal(NOW + 10 * LIFETIME_MS, NOW), None);
    }

    #[test]
    fn extreme_clocks_do_not_overflow() {
        // A millisecond left at the end of the epoch: renewed, and saturated
        // rather than wrapped into the past.
        assert_eq!(renewal(i64::MAX, i64::MAX - 1), Some(i64::MAX));
        assert_eq!(renewal(i64::MIN, i64::MAX), None);
        // An expiry a lifetime beyond the start of the epoch is left alone.
        assert_eq!(renewal(1, i64::MIN), None);
    }

    #[test]
    fn a_family_under_the_cap_gives_up_nothing() {
        assert_eq!(crowded_out(0), 0);
        assert_eq!(crowded_out(MAX_SESSIONS - 2), 0);
        // The last free place: the new phone takes it, nobody is pushed out.
        assert_eq!(crowded_out(MAX_SESSIONS - 1), 0);
    }

    #[test]
    fn a_full_family_gives_up_its_least_recently_used_session() {
        assert_eq!(crowded_out(MAX_SESSIONS), 1);
    }

    #[test]
    fn a_family_already_over_the_cap_is_brought_back_to_it() {
        // Every database paired before the cap existed can be here.
        assert_eq!(crowded_out(MAX_SESSIONS + 1), 2);
        assert_eq!(crowded_out(MAX_SESSIONS + 5), 6);
        // Nothing overflows or underflows for a count that could not happen; the one
        // place being made saturates away at the very top.
        assert_eq!(crowded_out(usize::MAX), usize::MAX - MAX_SESSIONS);
    }

    #[test]
    fn the_session_cap_matches_the_channel_limit() {
        // `policies::insert_remote` refuses a ninth relay channel for the household.
        // A family that may hold more sessions than channels can lock itself out of
        // away-from-home access with sessions it has forgotten.
        assert_eq!(MAX_SESSIONS, 8);
    }

    #[test]
    fn the_idle_window_is_thirty_days() {
        // Long enough to survive a holiday, since a home-network session cannot be
        // renewed from away. Changing this changes how long a phone nobody uses -
        // one left behind, or replaced - keeps local access.
        assert_eq!(LIFETIME_MS, 2_592_000_000);
    }
}
