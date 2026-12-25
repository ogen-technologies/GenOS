use gen_telephony::{Error, esim::es10::*};

#[test]
fn independent_management_and_iso_apdu_vectors() {
    // DER encodings from SGP.22 ES10c ASN.1 and ISO7816/GP STORE DATA.
    let iccid = Iccid::new([0x98, 0x10, 0x32, 0x54, 0x76, 0x98, 0x10, 0x32, 0x54, 0xf6]).unwrap();
    let mut output = [0; 64];
    let len = management(Management::Enable, &iccid, &mut output).unwrap();
    assert_eq!(
        &output[..len],
        &[
            0xbf, 0x31, 0x11, 0xa0, 0x0c, 0x5a, 10, 0x98, 0x10, 0x32, 0x54, 0x76, 0x98, 0x10, 0x32,
            0x54, 0xf6, 0x81, 1, 0xff
        ]
    );
    let apdu = store_data(0, 0, true, &output[..len]).unwrap();
    assert_eq!(&apdu.as_bytes()[..5], &[0x80, 0xe2, 0x91, 0, 20]);
    assert_eq!(apdu.as_bytes().last(), Some(&0));
    assert_eq!(
        get_response(1, 256).unwrap().as_bytes(),
        &[1, 0xc0, 0, 0, 0]
    );
    assert_eq!(
        select(0).unwrap().as_bytes(),
        &[
            0, 0xa4, 4, 0, 16, 0xa0, 0, 0, 5, 0x59, 0x10, 0x10, 0xff, 0xff, 0xff, 0xff, 0x89, 0, 0,
            1, 0, 0
        ]
    );
    assert!(management_result(Management::Enable, &[0xbf, 0x31, 3, 0x80, 1, 0]).is_ok());
    assert_eq!(
        management_result(Management::Enable, &[0xbf, 0x31, 3, 0x80, 1, 3]),
        Err(Error::Rejected)
    );
    assert!(management_result(Management::Enable, &[0x90, 0]).is_err());
    assert!(management_result(Management::Disable, &[0xbf, 0x31, 3, 0x80, 1, 0]).is_err());
}

#[test]
fn scalar_responses_require_real_data_not_success_status() {
    let mut challenge_pdu = vec![0xbf, 0x2e, 18, 0x80, 16];
    challenge_pdu.extend(0..16);
    assert_eq!(
        challenge(&challenge_pdu).unwrap(),
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]
    );
    for len in 0..challenge_pdu.len() {
        assert!(challenge(&challenge_pdu[..len]).is_err());
    }
    assert!(challenge(&[0x90, 0]).is_err());
    let mut eid_pdu = vec![0xbf, 0x3e, 18, 0x5a, 16];
    eid_pdu.extend_from_slice(&[0x89; 16]);
    assert_eq!(eid(&eid_pdu).unwrap(), [0x89; 16]);
    eid_pdu[6] = 0xfa;
    assert!(eid(&eid_pdu).is_err());
    assert!(Iccid::new([0xff; 10]).is_err());
}

#[test]
fn confirmation_digest_matches_independent_sha256_reference() {
    // Python hashlib SHA256(SHA256(b"123456") + bytes.fromhex("01020304")).
    assert_eq!(
        confirmation_hash("123456", &[1, 2, 3, 4]).unwrap(),
        [
            0xc4, 0xbc, 0xdb, 0x6b, 0x1e, 0x08, 0xa1, 0x4f, 0xf5, 0x3c, 0xa6, 0x3e, 0x75, 0x34,
            0x96, 0x66, 0xe8, 0x9b, 0x30, 0x52, 0x6c, 0x26, 0x97, 0x88, 0x4a, 0x03, 0xfc, 0x93,
            0xde, 0x34, 0x45, 0xbe
        ]
    );
    assert!(confirmation_hash("", &[1]).is_err());
    assert_ne!(
        confirmation_hash("123456", &[1]).unwrap(),
        confirmation_hash("123456", &[2]).unwrap()
    );
}

#[test]
fn server_authentication_checks_challenge_and_exact_server_before_card() {
    let signed =
        b"\x30\x2e\x80\x01\x01\x81\x10abcdefghijklmnop\x83\x05smdp1\x84\x10ABCDEFGHIJKLMNOP";
    let mut signature = vec![0x5f, 0x37, 64];
    signature.extend_from_slice(&[1; 64]);
    let mut key = vec![4, 20];
    key.extend_from_slice(&[2; 20]);
    let auth = ServerAuthentication {
        signed,
        signature: &signature,
        ci_key: &key,
        certificate: &[0x30, 1, 0],
    };
    assert!(auth.validate(&[1], b"abcdefghijklmnop", "smdp1").is_ok());
    assert_eq!(
        auth.validate(&[2], b"abcdefghijklmnop", "smdp1"),
        Err(Error::Stale)
    );
    assert_eq!(
        auth.validate(&[1], b"abcdefghijklmnop", "smdp2"),
        Err(Error::Stale)
    );
    assert!(authenticated_response(0xbf38, &[0xbf, 0x38, 5, 0xa1, 3, 2, 1, 1], &[1]).is_err());
    assert!(authenticated_response(0xbf38, &[0xbf, 0x38, 2, 0xa0, 0], &[1]).is_err());
}

fn der(tag: &[u8], value: &[u8]) -> Vec<u8> {
    let mut out = tag.to_vec();
    if value.len() < 128 {
        out.push(value.len() as u8);
    } else if value.len() < 256 {
        out.extend_from_slice(&[0x81, value.len() as u8]);
    } else {
        out.extend_from_slice(&[0x82, (value.len() >> 8) as u8, value.len() as u8]);
    }
    out.extend_from_slice(value);
    out
}
fn package() -> Vec<u8> {
    // Hand-built SGP.22 ASN.1 vector, independent of the production encoder.
    let mut secure = vec![
        0x82, 1, 1, 0x80, 1, 1, 0xa6, 9, 0x80, 1, 0x88, 0x81, 1, 0x10, 0x84, 1, 1,
    ];
    let mut key = vec![4];
    key.extend_from_slice(&[7; 64]);
    secure.extend(der(&[0x5f, 0x49], &key));
    secure.extend(der(&[0x5f, 0x37], &[8; 64]));
    let mut body = der(&[0xbf, 0x23], &secure);
    body.extend(der(&[0xa0], &[0x87, 1, 1]));
    body.extend(der(&[0xa1], &[0x88, 1, 2]));
    body.extend(der(&[0xa3], &der(&[0x86], &[3; 60000])));
    der(&[0xbf, 0x36], &body)
}
struct ReadOnly {
    bytes: Vec<u8>,
    reads: usize,
    total: usize,
}
impl gen_telephony::private_io::Store for ReadOnly {
    fn reserve(&mut self, _: u32) -> Result<gen_telephony::private_io::BlobId, Error> {
        unreachable!()
    }
    fn append(
        &mut self,
        _: gen_telephony::private_io::BlobId,
        _: u32,
        _: &[u8],
    ) -> Result<(), Error> {
        unreachable!()
    }
    fn seal(
        &mut self,
        _: gen_telephony::private_io::BlobId,
        _: u32,
        _: [u8; 32],
    ) -> Result<gen_telephony::private_io::Blob, Error> {
        unreachable!()
    }
    fn read(
        &mut self,
        _: &gen_telephony::private_io::Blob,
        offset: u32,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        assert!(out.len() <= 4096);
        let bytes = &self.bytes[offset as usize..];
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
        self.reads += 1;
        self.total += n;
        Ok(n)
    }
    fn discard(&mut self, _: gen_telephony::private_io::BlobId) -> Result<(), Error> {
        unreachable!()
    }
    fn checkpoint(&mut self, _: u64, _: u64, _: &[u8]) -> Result<(), Error> {
        unreachable!()
    }
}
#[test]
fn independent_bpp_partition_matches_streamed_headers_without_reading_payload() {
    use gen_telephony::private_io::{Blob, BlobId};
    let bytes = package();
    let plan = PackagePlan::new(&bytes, &[1]).unwrap();
    // BF36+BF23, whole A0, A1 header, 88 child, A3 header, 86 child.
    assert_eq!(plan.segments().len(), 6);
    let mut at = 0;
    for range in plan.segments() {
        assert_eq!(range.offset, at);
        at += range.length;
    }
    assert_eq!(at, bytes.len() as u32);
    let blob = Blob {
        id: BlobId(1),
        length: bytes.len() as u32,
        sha256: [1; 32],
    };
    let mut store = ReadOnly {
        bytes,
        reads: 0,
        total: 0,
    };
    let streamed = PackagePlan::from_blob(&mut store, &blob, &[1]).unwrap();
    assert_eq!(plan.segments(), streamed.segments());
    assert!(store.reads <= 10);
    assert!(store.total < 512);
    assert!(PackagePlan::from_blob(&mut store, &blob, &[2]).is_err());
    for n in [0, 1, 2, 3, 4, 100, blob.length as usize - 1] {
        assert!(PackagePlan::new(&store.bytes[..n], &[1]).is_err());
    }
    let n = store.bytes.len();
    store.bytes[n - 60004] = 0x85;
    assert!(PackagePlan::from_blob(&mut store, &blob, &[1]).is_err());
}
