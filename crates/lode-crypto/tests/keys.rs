//! Published vectors, round trips of every encoding, and input that is not a key.
use lode_crypto::{Curve, Error, Hash, Key, Kind, Mode, unwrap, wrap};

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}
const CURVES: [Kind; 3] = [
    Kind::Ec(Curve::P256),
    Kind::Ec(Curve::P384),
    Kind::Ec(Curve::P521),
];
const PAIRS: [Kind; 5] = [CURVES[0], CURVES[1], CURVES[2], Kind::Ed25519, Kind::X25519];
const HASHES: [Hash; 4] = [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512];

#[test]
fn every_encoding_gives_the_key_back() {
    let rsa = Key::generate_rsa(1024, &[1, 0, 1]).unwrap();
    assert_eq!(rsa.modulus(), Some((1024, vec![1, 0, 1])));
    let mut keys = vec![(Kind::Rsa, rsa)];
    keys.extend(PAIRS.map(|kind| (kind, Key::generate(kind).unwrap())));
    for (kind, key) in keys {
        let public = key.public();
        assert!(key.is_private() && !public.is_private());
        let spki = public.spki().unwrap();
        let pkcs8 = key.pkcs8().unwrap();
        let again = Key::from_pkcs8(kind, &pkcs8).unwrap();
        assert_eq!(again.pkcs8().unwrap(), pkcs8, "{kind:?}");
        assert_eq!(again.public().spki().unwrap(), spki, "{kind:?}");
        let again = Key::from_spki(kind, &spki).unwrap();
        assert_eq!(again.spki().unwrap(), spki, "{kind:?}");
        let again = Key::from_parts(kind, &key.parts().unwrap()).unwrap();
        assert_eq!(again.pkcs8().unwrap(), pkcs8, "{kind:?}");
        let again = Key::from_parts(kind, &public.parts().unwrap()).unwrap();
        assert_eq!(again.spki().unwrap(), spki, "{kind:?}");
        if kind != Kind::Rsa {
            let again = Key::from_raw(kind, &public.raw().unwrap()).unwrap();
            assert_eq!(again.spki().unwrap(), spki, "{kind:?}");
        }
        // The halves do not stand in for each other.
        assert!(key.spki().is_err() && public.pkcs8().is_err() && key.raw().is_err());
        // Cut short, extended, or for another algorithm.
        for der in [&spki, &*pkcs8] {
            for end in 0..der.len() {
                assert!(Key::from_spki(kind, &der[..end]).is_err());
                assert!(Key::from_pkcs8(kind, &der[..end]).is_err());
            }
            let longer = [der, &[0][..]].concat();
            assert!(Key::from_spki(kind, &longer).is_err());
            assert!(Key::from_pkcs8(kind, &longer).is_err());
        }
        for other in PAIRS.into_iter().chain([Kind::Rsa]) {
            if other != kind {
                assert!(Key::from_spki(other, &spki).is_err());
                assert!(Key::from_pkcs8(other, &pkcs8).is_err());
            }
        }
    }
}

#[test]
fn a_private_key_with_the_public_half_of_another_is_refused() {
    for kind in PAIRS {
        let mut parts = Key::generate(kind).unwrap().parts().unwrap();
        parts.d = Key::generate(kind).unwrap().parts().unwrap().d;
        assert_eq!(Key::from_parts(kind, &parts).err(), Some(Error::Data));
        parts.d = None;
        parts.x = parts.x.map(|x| x[1..].to_vec());
        assert_eq!(Key::from_parts(kind, &parts).err(), Some(Error::Data));
    }
    let key = Key::generate_rsa(1024, &[3]).unwrap();
    let mut parts = key.parts().unwrap();
    parts.qi = parts.dq.clone();
    assert_eq!(Key::from_parts(Kind::Rsa, &parts).err(), Some(Error::Data));
    parts.qi = None;
    assert_eq!(Key::from_parts(Kind::Rsa, &parts).err(), Some(Error::Data));
}

#[test]
fn signatures_fit_their_message_and_hash_only() {
    for kind in CURVES {
        let (key, other) = (Key::generate(kind).unwrap(), Key::generate(kind).unwrap());
        for hash in HASHES {
            let mut signature = key.sign_ecdsa(hash, b"text").unwrap();
            let public = key.public();
            let check =
                |data: &[u8], signature: &[u8]| public.verify_ecdsa(hash, data, signature).unwrap();
            assert!(check(b"text", &signature));
            assert!(!check(b"texT", &signature));
            assert!(!check(b"text", &signature[1..]) && !check(b"text", &[]));
            assert!(
                !other
                    .public()
                    .verify_ecdsa(hash, b"text", &signature)
                    .unwrap()
            );
            signature[5] ^= 1;
            assert!(!check(b"text", &signature));
        }
        assert_eq!(
            key.verify_ecdsa(Hash::Sha1, &[], &[]),
            Err(Error::Operation)
        );
    }
    let key = Key::generate_rsa(2048, &[1, 0, 1]).unwrap();
    for hash in HASHES {
        for salt in [None, Some(0), Some(20)] {
            let signature = key.sign_rsa(hash, salt, b"text").unwrap();
            let public = key.public();
            assert!(public.verify_rsa(hash, salt, b"text", &signature).unwrap());
            assert!(!public.verify_rsa(hash, salt, b"texT", &signature).unwrap());
            assert!(
                !public
                    .verify_rsa(hash, Some(8), b"text", &signature)
                    .unwrap()
            );
        }
        assert_eq!(
            key.sign_rsa(hash, Some(usize::MAX), b"").err(),
            Some(Error::Operation)
        );
        assert_eq!(
            key.sign_rsa(hash, Some(256), b"").err(),
            Some(Error::Operation)
        );
        let sealed = key.public().encrypt_oaep(hash, b"for", b"secret").unwrap();
        assert_eq!(key.decrypt_oaep(hash, b"for", &sealed).unwrap(), b"secret");
        assert_eq!(key.decrypt_oaep(hash, b"", &sealed), Err(Error::Operation));
        assert_eq!(key.decrypt_oaep(hash, b"for", b""), Err(Error::Operation));
        let long = [0; 256];
        assert!(key.public().encrypt_oaep(hash, b"", &long).is_err());
    }
}

#[test]
fn exponents_and_lengths_without_an_rsa_key_end_at_once() {
    for e in [
        &[][..],
        &[0],
        &[1],
        &[0, 1],
        &[2],
        &[1, 0, 0],
        &[1, 0, 0, 0, 1],
    ] {
        assert_eq!(Key::generate_rsa(2048, e).err(), Some(Error::Operation));
    }
    for bits in [0, 512, 1023, 2047, 4104, usize::MAX] {
        assert_eq!(Key::generate_rsa(bits, &[3]).err(), Some(Error::Operation));
    }
}

#[test]
fn ed25519_follows_rfc_8032() {
    // 7.1, test 2.
    let seed = hex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb");
    let der = [hex("302e020100300506032b657004220420"), seed].concat();
    let key = Key::from_pkcs8(Kind::Ed25519, &der).unwrap();
    let public = key.public();
    assert_eq!(
        public.raw().unwrap(),
        hex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c")
    );
    let signature = key.sign_ed25519(&[0x72]).unwrap();
    assert_eq!(
        signature,
        hex(
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da
             085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
        )
    );
    assert!(public.verify_ed25519(&[0x72], &signature).unwrap());
    assert!(!public.verify_ed25519(&[0x73], &signature).unwrap());
    // The identity as key: R = identity and s = 0 would fit every message.
    let mut one = [0; 64];
    one[0] = 1;
    let weak = Key::from_raw(Kind::Ed25519, &one[..32]).unwrap();
    assert!(!weak.verify_ed25519(b"any", &one).unwrap());
}

#[test]
fn both_sides_agree_on_a_secret() {
    for kind in [CURVES[0], CURVES[1], CURVES[2], Kind::X25519] {
        let (a, b) = (Key::generate(kind).unwrap(), Key::generate(kind).unwrap());
        let shared = a.agree(&b.public()).unwrap();
        assert_eq!(shared, b.agree(&a.public()).unwrap());
        assert!(a.agree(&b).is_err() && a.public().agree(&b.public()).is_err());
        let ed = Key::generate(Kind::Ed25519).unwrap();
        assert!(a.agree(&ed.public()).is_err());
    }
    // RFC 7748, 6.1.
    let key = |text: &str| {
        let der = [hex("302e020100300506032b656e04220420"), hex(text)].concat();
        Key::from_pkcs8(Kind::X25519, &der).unwrap()
    };
    let alice = key("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
    let bob = Key::from_raw(
        Kind::X25519,
        &hex("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f"),
    )
    .unwrap();
    assert_eq!(
        *alice.agree(&bob).unwrap(),
        hex("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742")
    );
    let zero = Key::from_raw(Kind::X25519, &[0; 32]).unwrap();
    assert_eq!(alice.agree(&zero).err(), Some(Error::Operation));
}

#[test]
fn gcm_with_any_iv_and_tag() {
    // From McGrew and Viega, "The Galois/Counter Mode of Operation", test cases 5, 6, 11 and 17.
    let text = hex(
        "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39",
    );
    let data = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
    let key = hex("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308");
    let long = hex(
        "9313225df88406e555909c5aff5269aa6a7a9538534f7da1e4c303d2a318a728c3c0c95156809539fcf0e2429a6b525416aedbf5a0de6a57a637b39b",
    );
    let short = hex("cafebabefacedbad");
    for (size, iv, end) in [
        (16, &short, "3612d2e79e3b0785561be14aaca2fccb"),
        (16, &long, "619cc5aefffe0bfa462af43c1699d050"),
        (24, &short, "65dcc57fcf623a24094fcca40d3533f8"),
        (32, &short, "3a337dbf46a792c45e454913fe2ea8f2"),
    ] {
        let key = &key[..size];
        let end = hex(end);
        for bytes in [16, 15, 14, 13, 12, 8, 4] {
            let mode = Mode::Gcm {
                iv,
                data: &data,
                tag: bytes * 8,
            };
            let mut sealed = mode.encrypt(key, &text).unwrap();
            assert_eq!(sealed[text.len()..], end[..bytes as usize]);
            assert_eq!(mode.decrypt(key, &sealed).unwrap(), text);
            sealed[3] ^= 1;
            assert_eq!(mode.decrypt(key, &sealed), Err(Error::Operation));
            assert_eq!(mode.decrypt(key, &[0; 3]), Err(Error::Operation));
        }
    }
    // The same as ring where both can: a shorter tag takes the other path.
    let text = vec![7; 5000];
    for size in [16, 32] {
        let mode = |tag| Mode::Gcm {
            iv: &long[..12],
            data: &data,
            tag,
        };
        let whole = mode(128).encrypt(&key[..size], &text).unwrap();
        let part = mode(96).encrypt(&key[..size], &text).unwrap();
        assert_eq!(whole[..5012], part);
        assert_eq!(mode(128).decrypt(&key[..size], &whole).unwrap(), text);
    }
    let mode = |iv, tag| Mode::Gcm { iv, data: &[], tag };
    assert!(mode(&[], 128).encrypt(&key, &[]).is_err());
    assert!(mode(&short, 40).encrypt(&key, &[]).is_err());
    assert!(mode(&short, 128).encrypt(&key[..20], &[]).is_err());
}

#[test]
fn cbc_ctr_and_key_wrap() {
    // NIST SP 800-38A, F.5.1 and F.5.3.
    let text = hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
    let counter = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
    let ctr = |length| Mode::Ctr {
        counter: &counter,
        length,
    };
    let key = hex("2b7e151628aed2a6abf7158809cf4f3c");
    assert_eq!(
        ctr(128).encrypt(&key, &text).unwrap(),
        hex("874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff")
    );
    let key = hex("8e73b0f7da0e6452c810f32b809079e562f8ead2522c6b7b");
    assert_eq!(
        ctr(128).encrypt(&key, &text).unwrap(),
        hex("1abc932417521ca24f2b0459fe7e6e0b090339ec0aa6faefd5ccc2c6f4ce8e94")
    );
    // The count goes round within its bits: the second block has the counter with a last bit of 0.
    let two = ctr(1).encrypt(&key, &[0; 32]).unwrap();
    let mut first = counter.clone();
    first[15] = 0xfe;
    let other = Mode::Ctr {
        counter: &first,
        length: 1,
    };
    assert_eq!(two[16..], other.encrypt(&key, &[0; 16]).unwrap());
    assert!(ctr(1).encrypt(&key, &[0; 33]).is_err());
    assert!(ctr(0).encrypt(&key, &text).is_err() && ctr(129).encrypt(&key, &text).is_err());

    // F.2.1, with a block of padding after it.
    let iv: Vec<u8> = (0..16).collect();
    let key = hex("2b7e151628aed2a6abf7158809cf4f3c");
    let mode = Mode::Cbc { iv: &iv };
    let sealed = mode.encrypt(&key, &text).unwrap();
    assert_eq!(
        sealed[..32],
        hex("7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2")
    );
    assert_eq!(sealed.len(), 48);
    assert_eq!(mode.decrypt(&key, &sealed).unwrap(), text);
    assert!(mode.decrypt(&key, &sealed[..32]).is_err());
    assert!(mode.decrypt(&key, &sealed[..47]).is_err() && mode.decrypt(&key, &[]).is_err());
    assert!(Mode::Cbc { iv: &iv[1..] }.encrypt(&key, &text).is_err());

    // RFC 3394, 4.1 and 4.6.
    let key = hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    let data = hex("00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
    for (size, length, sealed) in [
        (16, 16, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5"),
        (
            32,
            32,
            "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21",
        ),
    ] {
        let (key, data) = (&key[..size], &data[..length]);
        let mut sealed = hex(sealed);
        assert_eq!(wrap(key, data).unwrap(), sealed);
        assert_eq!(unwrap(key, &sealed).unwrap(), data);
        sealed[9] ^= 1;
        assert_eq!(unwrap(key, &sealed), Err(Error::Operation));
    }
    assert!(wrap(&key, &data[..8]).is_err() && wrap(&key, &data[..17]).is_err());
    assert!(unwrap(&key, &data[..16]).is_err() && unwrap(&key, &[]).is_err());
}

#[test]
fn an_rsa_key_of_absurd_size_is_refused_at_once() {
    fn der(tag: u8, body: &[u8]) -> Vec<u8> {
        let length = (body.len() as u32).to_be_bytes();
        [&[tag, 0x84], &length[..], body].concat()
    }
    let long = vec![0x55; 4 << 20];
    let numbers = [
        &long[..],
        &[1, 0, 1],
        &long,
        &long,
        &long,
        &long,
        &long,
        &long,
    ];
    let numbers: Vec<u8> = numbers.iter().flat_map(|n| der(2, n)).collect();
    let key = der(0x30, &[&[2, 1, 0][..], &numbers].concat());
    let rsa = hex("300d06092a864886f70d0101010500");
    let info = [&[2, 1, 0][..], &rsa, &der(4, &key)].concat();
    let start = std::time::Instant::now();
    let read = Key::from_pkcs8(Kind::Rsa, &der(0x30, &info));
    assert_eq!(read.err(), Some(Error::Data));
    assert!(start.elapsed().as_secs() < 5);
}
