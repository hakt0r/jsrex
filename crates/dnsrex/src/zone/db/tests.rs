    use super::*;
    use crate::zone::parse;

    const DATA: &str = "\
$TTL 300
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
= ns1.example.com:192.0.2.53
= *.example.com:192.0.2.9
6 *.example.com:2001:db8::9
= www.example.com:192.0.2.80
= *.sub.example.com:192.0.2.10
C *.alias.example.com:www.example.com
= host.branch.example.com:192.0.2.11
";

    fn name(text: &str) -> Name {
        Name::from_text(text).unwrap()
    }

    #[test]
    fn wildcard_a_and_aaaa_use_the_queried_owner() {
        let db = parse(DATA).unwrap();
        let qname = name("x.example.com");
        let answer = db.lookup(&qname, A);
        assert_eq!(answer.answers.len(), 1);
        assert_eq!(answer.answers[0].name, name("*.example.com"));
        assert_eq!(answer.owner.as_ref(), Some(&qname));

        let answer = db.lookup(&qname, AAAA);
        assert_eq!(answer.answers.len(), 1);
        assert_eq!(answer.owner.as_ref(), Some(&qname));
    }

    #[test]
    fn wildcard_uses_the_closest_ancestor() {
        let db = parse(DATA).unwrap();
        let answer = db.lookup(&name("y.sub.example.com"), A);
        assert_eq!(answer.answers[0].name, name("*.sub.example.com"));
    }

    #[test]
    fn wildcard_cname_still_chases_the_chain() {
        let db = parse(DATA).unwrap();
        let qname = name("x.alias.example.com");
        let answer = db.lookup(&qname, A);
        assert_eq!(answer.owner.as_ref(), Some(&qname));
        assert_eq!(answer.answers.len(), 2);
        assert_eq!(answer.answers[0].rtype(), CNAME);
        assert_eq!(answer.answers[1].name, name("www.example.com"));
    }

    #[test]
    fn empty_non_terminal_suppresses_the_wildcard() {
        let db = parse(DATA).unwrap();
        let answer = db.lookup(&name("branch.example.com"), A);
        assert_eq!(answer.rcode, 0);
        assert!(answer.answers.is_empty());
        assert_eq!(answer.authority.len(), 1);
    }

    #[test]
    fn missing_names_outside_a_wildcard_are_nxdomain() {
        let db = parse("\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
= www.example.com:192.0.2.80
")
        .unwrap();
        let answer = db.lookup(&name("missing.example.com"), A);
        assert_eq!(answer.rcode, 3);
    }

    #[test]
    fn entries_describe_the_zone_in_sorted_order() {
        let db = parse("\
. example.com:ns1.example.com:hostmaster.example.com:7:3600:600:86400:60
& example.com:ns1.example.com
= ns1.example.com:192.0.2.53
@ example.com:mail.example.com:10
' example.com:\"v=spf1 -all\"
")
        .unwrap();
        let zone = &db.zones()[0];
        assert_eq!(zone.serial(), 7);
        assert_eq!(zone.record_count(), 5);
        let entries = zone.entries();
        assert_eq!(
            entries,
            vec![
                ZoneEntry {
                    name: "example.com".into(),
                    rtype: "MX",
                    ttl: 300,
                    value: "10 mail.example.com".into(),
                },
                ZoneEntry {
                    name: "example.com".into(),
                    rtype: "NS",
                    ttl: 300,
                    value: "ns1.example.com".into(),
                },
                ZoneEntry {
                    name: "example.com".into(),
                    rtype: "SOA",
                    ttl: 300,
                    value: "ns1.example.com hostmaster.example.com 7 3600 600 86400 60".into(),
                },
                ZoneEntry {
                    name: "example.com".into(),
                    rtype: "TXT",
                    ttl: 300,
                    value: "v=spf1 -all".into(),
                },
                ZoneEntry {
                    name: "ns1.example.com".into(),
                    rtype: "A",
                    ttl: 300,
                    value: "192.0.2.53".into(),
                },
            ]
        );
    }
