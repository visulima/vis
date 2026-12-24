//! The one question about a CA certificate file that decides whether the binary may trust it alone: is every certificate
//! in it one that OpenSSL, which Node verifies with, would also take as a root?
//!
//! The TLS library of this client takes every certificate it is given as a trust anchor and checks nothing about it: not its
//! validity period, not that it may sign certificates, not that it names itself as its issuer. OpenSSL checks all three, so
//! a file Node would refuse (an expired root, a certificate with `CA:FALSE`, an intermediate whose root is missing) would be
//! trusted here, and the run would write a database Node would never have fetched. [`is_plain_root`] reads the few fields
//! that decide it, and says `false` for anything it does not fully understand: a certificate it cannot parse, an extension
//! beyond the usual four, a version it does not know. A `false` is only ever a hand-over to Node.

#![cfg_attr(not(unix), allow(dead_code))]

/// A DER element: its tag, its content and what follows it.
fn element(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = data.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let count = usize::from(first & 0x7f);

        if count == 0 || count > 4 || rest.len() < count {
            return None;
        }

        (rest[..count].iter().fold(0usize, |length, byte| (length << 8) | usize::from(*byte)), &rest[count..])
    };

    (rest.len() >= length).then(|| (tag, &rest[..length], &rest[length..]))
}

/// The raw bytes of the element at the start of `data` with its header, and what follows.
fn raw(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let (_, _, rest) = element(data)?;

    Some((&data[..data.len() - rest.len()], rest))
}

/// Seconds since the epoch of a `UTCTime` or `GeneralizedTime`, which must end in `Z`.
fn time(tag: u8, text: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(text).ok()?.strip_suffix('Z')?;
    let digits = |from: usize, to: usize| -> Option<i64> { text.get(from..to)?.parse().ok() };
    let (year, rest) = match (tag, text.len()) {
        (0x17, 12) => {
            let year = digits(0, 2)?;

            (if year < 50 { 2000 + year } else { 1900 + year }, 2)
        }
        (0x18, 14) => (digits(0, 4)?, 4),
        _ => return None,
    };
    let (month, day, hour, minute, second) = (
        digits(rest, rest + 2)?,
        digits(rest + 2, rest + 4)?,
        digits(rest + 4, rest + 6)?,
        digits(rest + 6, rest + 8)?,
        digits(rest + 8, rest + 10)?,
    );

    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The day count since 1970-01-01 of a civil date (the inverse of `vis_core::date::civil_from_days`).
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}

const BASIC_CONSTRAINTS: [u8; 3] = [0x55, 0x1d, 0x13];
const KEY_USAGE: [u8; 3] = [0x55, 0x1d, 0x0f];
const SUBJECT_KEY_ID: [u8; 3] = [0x55, 0x1d, 0x0e];
const AUTHORITY_KEY_ID: [u8; 3] = [0x55, 0x1d, 0x23];

/// Whether the DER certificate is a self-issued, currently valid root that is a CA by `basicConstraints`, may sign
/// certificates if it says what it may do, and carries no extension beyond the four above. `now` is seconds since the epoch.
pub(crate) fn is_plain_root(der: &[u8], now: i64) -> bool {
    plain_root(der, now).unwrap_or(false)
}

fn plain_root(der: &[u8], now: i64) -> Option<bool> {
    let (_, certificate, _) = element(der)?;
    let (_, tbs, _) = element(certificate)?;
    let mut rest = tbs;

    // `[0]` version: only v3 (2), the one that has extensions at all.
    let (tag, version, after) = element(rest)?;

    if tag != 0xa0 || element(version)? != (0x02, &[2][..], &[][..]) {
        return Some(false);
    }

    rest = after;

    let (_, _serial, after) = element(rest)?;
    let (_, _algorithm, after) = element(after)?;
    let (issuer, after) = raw(after)?;
    let (_, validity, after) = element(after)?;
    let (subject, after) = raw(after)?;
    let (_, _key, after) = element(after)?;
    let (not_before_tag, not_before, validity_rest) = element(validity)?;
    let (not_after_tag, not_after, _) = element(validity_rest)?;

    if issuer != subject || time(not_before_tag, not_before)? > now || time(not_after_tag, not_after)? < now {
        return Some(false);
    }

    // `[3]` extensions, after the optional unique identifiers `[1]` and `[2]`, which this does not take.
    let (tag, wrapped, _) = element(after)?;

    if tag != 0xa3 {
        return Some(false);
    }

    let (_, mut extensions, _) = element(wrapped)?;
    let mut is_ca = false;

    while !extensions.is_empty() {
        let (_, extension, after) = element(extensions)?;
        let (_, id, body) = element(extension)?;
        // `critical` is optional, then the value in an octet string.
        let (tag, first, body_rest) = element(body)?;
        let value = if tag == 0x01 { element(body_rest)?.1 } else { first };

        if id == BASIC_CONSTRAINTS {
            let (_, constraints, _) = element(value)?;

            is_ca = matches!(element(constraints), Some((0x01, [0xff], _)));
        } else if id == KEY_USAGE {
            // A BIT STRING: the unused-bits byte, then the bits from the most significant; `keyCertSign` is bit 5.
            let (_, bits, _) = element(value)?;

            if bits.get(1).is_none_or(|byte| byte & 0x04 == 0) {
                return Some(false);
            }
        } else if id != SUBJECT_KEY_ID && id != AUTHORITY_KEY_ID {
            return Some(false);
        }

        extensions = after;
    }

    Some(is_ca)
}

#[cfg(test)]
mod tests {
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair, KeyUsagePurpose};

    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn der(configure: impl FnOnce(&mut CertificateParams)) -> Vec<u8> {
        let mut params = CertificateParams::new(Vec::new()).unwrap();

        params.distinguished_name.push(DnType::CommonName, "test root");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        params.not_after = rcgen::date_time_ymd(2040, 1, 1);
        configure(&mut params);

        params.self_signed(&KeyPair::generate().unwrap()).unwrap().der().to_vec()
    }

    #[test]
    fn a_valid_self_signed_ca_is_a_plain_root() {
        assert!(is_plain_root(&der(|_| {}), NOW));
        assert!(is_plain_root(&der(|params| params.key_usages = vec![]), NOW));
        assert!(is_plain_root(&der(|params| params.is_ca = IsCa::Ca(BasicConstraints::Constrained(1))), NOW));
    }

    #[test]
    fn what_openssl_would_refuse_as_a_root_is_not_plain() {
        // Expired, not yet valid, not a CA, no basic constraints, a key that may not sign certificates.
        assert!(!is_plain_root(&der(|params| params.not_after = rcgen::date_time_ymd(2021, 1, 1)), NOW));
        assert!(!is_plain_root(&der(|params| params.not_before = rcgen::date_time_ymd(2035, 1, 1)), NOW));
        assert!(!is_plain_root(&der(|params| params.is_ca = IsCa::ExplicitNoCa), NOW));
        assert!(!is_plain_root(&der(|params| params.is_ca = IsCa::NoCa), NOW));
        assert!(!is_plain_root(&der(|params| params.key_usages = vec![KeyUsagePurpose::DigitalSignature]), NOW));
        // Extensions beyond the four this reads, which may restrict what the root is trusted for.
        assert!(!is_plain_root(
            &der(|params| params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ClientAuth]),
            NOW
        ));
        assert!(!is_plain_root(
            &der(|params| params.name_constraints = Some(rcgen::NameConstraints {
                permitted_subtrees: vec![rcgen::GeneralSubtree::DnsName("a.test".into())],
                excluded_subtrees: vec![]
            })),
            NOW
        ));
    }

    #[test]
    fn an_intermediate_is_not_a_root() {
        let root_key = KeyPair::generate().unwrap();
        let mut root = CertificateParams::new(Vec::new()).unwrap();

        root.distinguished_name.push(DnType::CommonName, "root");
        root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);

        let root = root.self_signed(&root_key).unwrap();
        let mut middle = CertificateParams::new(Vec::new()).unwrap();

        middle.distinguished_name.push(DnType::CommonName, "middle");
        middle.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        middle.not_before = rcgen::date_time_ymd(2020, 1, 1);
        middle.not_after = rcgen::date_time_ymd(2040, 1, 1);

        let middle = middle.signed_by(&KeyPair::generate().unwrap(), &root, &root_key).unwrap();

        assert!(!is_plain_root(middle.der(), NOW));
    }

    #[test]
    fn what_is_not_a_certificate_is_not_a_plain_root() {
        for bytes in [&[][..], b"x", &[0x30, 0x03, 0x01, 0x01, 0x01], &[0x30, 0x84, 0xff, 0xff, 0xff, 0xff]] {
            assert!(!is_plain_root(bytes, NOW));
        }

        let mut truncated = der(|_| {});

        truncated.truncate(truncated.len() - 10);
        assert!(!is_plain_root(&truncated, NOW));
    }

    #[test]
    fn the_civil_date_of_a_day_count_round_trips() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2024, 2, 29), 19_782);
        assert_eq!(vis_core::date::civil_from_days(days_from_civil(2038, 1, 19)), (2038, 1, 19));
    }
}
