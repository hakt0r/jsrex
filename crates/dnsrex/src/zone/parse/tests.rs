    use super::*;
    use crate::record::{A, AAAA, CNAME, MX, NS, PTR, SRV, TXT};

    const DATA: &str = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
& example.com:ns2.example.com
= ns1.example.com:192.0.2.53
6 ns1.example.com:2001:db8::53
= www.example.com:192.0.2.80
6 www.example.com:2001:db8::80
C alias.example.com:www.example.com
@ example.com:mail.example.com:10
' example.com:\"v=spf1 -all\"
S _https._tcp.example.com:www.example.com:443:0:5
";

    #[test]
    fn parses_a_zone() {
        let db = parse(DATA).unwrap();
        assert_eq!(db.zones().len(), 1);
        let zone = &db.zones()[0];
        assert_eq!(zone.apex.to_text(), "example.com");
        assert_eq!(zone.negative_ttl, 60);
    }

    #[test]
    fn rejects_cname_coexistence() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
= www.example.com:192.0.2.80
C www.example.com:other.example.com
";
        assert!(parse(data).is_err());
    }

    #[test]
    fn rejects_missing_apex_ns() {
        let data = ". example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60\n";
        assert!(parse(data).is_err());
    }

    #[test]
    fn rejects_cname_loops() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
\
& example.com:ns1.example.com
\
C a.example.com:b.example.com
\
C b.example.com:a.example.com
";
        assert!(parse(data).is_err());
    }

    #[test]
    fn auto_ptr_lands_in_a_reverse_zone() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
\
& example.com:ns1.example.com
\
+ www.example.com:192.0.2.80
\
. 2.0.192.in-addr.arpa:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
\
& 2.0.192.in-addr.arpa:ns1.example.com
";
        let db = parse(data).unwrap();
        let answer = db.lookup(
            &Name::from_text("80.2.0.192.in-addr.arpa").unwrap(),
            crate::record::PTR,
        );
        assert_eq!(answer.answers.len(), 1);
    }

    fn find<'a>(db: &'a Db, owner: &str, rtype: u16) -> &'a Rr {
        let name = Name::from_text(owner).unwrap();
        db.zones()[0]
            .nodes
            .get(&name)
            .unwrap()
            .iter()
            .find(|rr| rr.rtype() == rtype)
            .unwrap()
    }

    #[test]
    fn trailing_ttl_applies_to_each_kind() {
        let data = "\
$TTL 300
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com:43200
= ns1.example.com:192.0.2.53:43200
6 ns1.example.com:20010db8000000000000000000000001:43200
+ web.example.com:192.0.2.81:600
+ web.example.com:192.0.2.82:610
C alias.example.com:web.example.com:700
@ example.com:mail.example.com:10:800
' example.com:\"v=spf1 -all\":900
^ ptr.example.com:web.example.com:1000
S _https._tcp.example.com:web.example.com:443:0:5:1100
3 legacy.example.com:20010db8000000000000000000000001:1200
";
        let db = parse(data).unwrap();
        assert_eq!(find(&db, "example.com", NS).ttl, 43200);
        assert_eq!(find(&db, "ns1.example.com", A).ttl, 43200);
        assert_eq!(find(&db, "ns1.example.com", AAAA).ttl, 43200);
        assert_eq!(find(&db, "alias.example.com", CNAME).ttl, 700);
        assert_eq!(find(&db, "example.com", MX).ttl, 800);
        assert_eq!(find(&db, "example.com", TXT).ttl, 900);
        assert_eq!(find(&db, "ptr.example.com", PTR).ttl, 1000);
        assert_eq!(find(&db, "_https._tcp.example.com", SRV).ttl, 1100);
        assert_eq!(find(&db, "legacy.example.com", AAAA).ttl, 1200);
        let web = Name::from_text("web.example.com").unwrap();
        let ttls: Vec<u32> = db.zones()[0]
            .nodes
            .get(&web)
            .unwrap()
            .iter()
            .map(|rr| rr.ttl)
            .collect();
        assert_eq!(ttls, vec![600, 610]);
    }

    #[test]
    fn soa_rejects_a_trailing_ttl() {
        let data = ". example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60:120\n";
        assert!(parse(data).is_err());
    }

    #[test]
    fn legacy_hex_aaaa_parses_for_6_and_3() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
6 six.example.com:20010db8000000000000000000000001
3 three.example.com:20010db8000000000000000000000001
";
        let db = parse(data).unwrap();
        let expected: Ipv6Addr = "2001:db8::1".parse().unwrap();
        assert_eq!(find(&db, "six.example.com", AAAA).data, Rdata::Aaaa(expected));
        assert_eq!(find(&db, "three.example.com", AAAA).data, Rdata::Aaaa(expected));
    }

    #[test]
    fn octal_txt_escapes_are_decoded() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
' example.com:\"v=DMARC1;\\040p=quarantine;mailto\\072spam@example.com\"
' back.example.com:\"back\\\\slash\"
";
        let db = parse(data).unwrap();
        assert_eq!(
            find(&db, "example.com", TXT).data,
            Rdata::Txt(b"v=DMARC1; p=quarantine;mailto:spam@example.com".to_vec())
        );
        assert_eq!(
            find(&db, "back.example.com", TXT).data,
            Rdata::Txt(b"back\\slash".to_vec())
        );
    }

    #[test]
    fn auto_ptr_is_soft_outside_a_reverse_zone() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
+ www.example.com:192.0.2.80
";
        let db = parse(data).unwrap();
        let answer = db.lookup(&Name::from_text("www.example.com").unwrap(), A);
        assert_eq!(answer.answers.len(), 1);
    }
