//! Algoritmos del Standard Security Handler (§7.6.4): clave del archivo a
//! partir de la contraseña y comprobación de las contraseñas de usuario y de
//! propietario, revisiones 2 a 6.

use md5::{Digest, Md5};
use sha2::{Sha256, Sha384, Sha512};
use unicode_normalization::UnicodeNormalization;

use super::cipher::{aes_cbc_decrypt_raw, aes_cbc_encrypt_raw, rc4};
use crate::object::ObjectId;

/// Relleno de las contraseñas de R2 a R4 (§7.6.4.3.2, algoritmo 2, paso a).
const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

/// Longitud máxima de una contraseña R5/R6 en UTF-8 (algoritmo 2.A).
const MAX_UTF8_PASSWORD: usize = 127;

/// Qué contraseña abrió el archivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Auth {
    User,
    Owner,
}

/// Entradas del diccionario de cifrado que intervienen en la autenticación.
#[derive(Debug, Clone)]
pub(super) struct Params<'a> {
    /// `/R`, entre 2 y 6.
    pub(super) revision: u8,
    /// Longitud de la clave del archivo en bytes (5 a 16; 32 en R5/R6).
    pub(super) key_len: usize,
    /// `/O` y `/U`: al menos 32 bytes en R2 a R4 y 48 en R5/R6.
    pub(super) owner: &'a [u8],
    pub(super) user: &'a [u8],
    /// `/OE` y `/UE` (solo R5/R6): al menos 32 bytes.
    pub(super) owner_key: &'a [u8],
    pub(super) user_key: &'a [u8],
    /// `/P` como entero de 32 bits.
    pub(super) permissions: u32,
    /// Primer elemento de `/ID` del trailer (vacío si no hay).
    pub(super) first_id: &'a [u8],
    /// `/EncryptMetadata`.
    pub(super) encrypt_metadata: bool,
}

impl Params<'_> {
    /// Las entradas tienen las longitudes mínimas de su revisión.
    pub(super) fn is_well_formed(&self) -> bool {
        match self.revision {
            2 => self.owner.len() >= 32 && self.user.len() >= 32,
            3 | 4 => self.owner.len() >= 32 && self.user.len() >= 16,
            5 | 6 => {
                self.owner.len() >= 48
                    && self.user.len() >= 48
                    && self.owner_key.len() >= 32
                    && self.user_key.len() >= 32
            }
            _ => false,
        }
    }
}

/// Contraseña aceptada por [`authenticate`].
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Authenticated {
    /// Clave del archivo.
    pub key: Vec<u8>,
    pub auth: Auth,
    /// Bytes de la contraseña que se aceptaron: la forma normalizada con
    /// `SASLprep` (R5 y R6), Latin-1 o los bytes UTF-8 originales.
    pub password: Vec<u8>,
}

/// Autentica `password` como contraseña de usuario y, si no lo es, como
/// contraseña de propietario.
///
/// Requiere `params.is_well_formed()`.
pub(super) fn authenticate(params: &Params<'_>, password: &str) -> Option<Authenticated> {
    if !params.is_well_formed() {
        return None;
    }
    let candidates = if params.revision >= 5 {
        // La norma pide SASLprep; algunos productores no lo aplican.
        let mut prepared = saslprep(password).into_bytes();
        prepared.truncate(MAX_UTF8_PASSWORD);
        let mut raw = password.as_bytes().to_vec();
        raw.truncate(MAX_UTF8_PASSWORD);
        vec![prepared, raw]
    } else {
        // La norma pide PDFDocEncoding; en la práctica se usa Latin-1 o UTF-8.
        vec![latin1(password), password.as_bytes().to_vec()]
    };

    let mut tried: Vec<&[u8]> = Vec::new();
    for candidate in &candidates {
        if tried.contains(&candidate.as_slice()) {
            continue;
        }
        tried.push(candidate);
        let found = if params.revision >= 5 {
            authenticate_aes256(params, candidate)
        } else {
            authenticate_rc4(params, candidate)
        };
        if let Some((key, auth)) = found {
            return Some(Authenticated {
                key,
                auth,
                password: candidate.clone(),
            });
        }
    }
    None
}

/// Clave de un objeto (algoritmo 1): MD5 de la clave del archivo, el número
/// y la generación del objeto (más `sAlT` con AES), truncado a `n + 5` bytes
/// con un máximo de 16.
pub(super) fn object_key(file_key: &[u8], id: ObjectId, aes: bool) -> Vec<u8> {
    let number = id.number.to_le_bytes();
    let generation = id.generation.to_le_bytes();
    let mut hasher = Md5::new();
    hasher.update(file_key);
    hasher.update(&number[..3]);
    hasher.update(generation);
    if aes {
        hasher.update(b"sAlT");
    }
    let digest = hasher.finalize();
    digest[..(file_key.len() + 5).min(16)].to_vec()
}

// --- R2 a R4 ---

fn authenticate_rc4(params: &Params<'_>, password: &[u8]) -> Option<(Vec<u8>, Auth)> {
    let padded = pad_password(password);
    if let Some(key) = user_key_rc4(params, &padded) {
        return Some((key, Auth::User));
    }
    let user_password = owner_to_user_password(params, &padded);
    user_key_rc4(params, &user_password).map(|key| (key, Auth::Owner))
}

/// Algoritmos 2 y 4/5: clave del archivo para la contraseña de usuario
/// (ya rellenada), si es la correcta.
fn user_key_rc4(params: &Params<'_>, padded: &[u8; 32]) -> Option<Vec<u8>> {
    let key = file_key_rc4(params, padded);
    let matches = if params.revision == 2 {
        // Algoritmo 4: U es el relleno cifrado con la clave.
        rc4(&key, &PAD) == params.user[..32]
    } else {
        // Algoritmo 5: solo cuentan los 16 primeros bytes de U.
        let mut hasher = Md5::new();
        hasher.update(PAD);
        hasher.update(params.first_id);
        let mut value = rc4(&key, &hasher.finalize());
        for round in 1..=19u8 {
            value = rc4(&xor_key(&key, round), &value);
        }
        value[..] == params.user[..16]
    };
    matches.then_some(key)
}

/// Algoritmo 2: clave del archivo a partir de la contraseña rellenada.
fn file_key_rc4(params: &Params<'_>, padded: &[u8; 32]) -> Vec<u8> {
    let mut hasher = Md5::new();
    hasher.update(padded);
    hasher.update(&params.owner[..32]);
    hasher.update(params.permissions.to_le_bytes());
    hasher.update(params.first_id);
    if params.revision >= 4 && !params.encrypt_metadata {
        hasher.update([0xFF; 4]);
    }
    let mut digest = hasher.finalize();
    let n = params.key_len;
    if params.revision >= 3 {
        for _ in 0..50 {
            digest = Md5::digest(&digest[..n]);
        }
    }
    digest[..n].to_vec()
}

/// Algoritmo 7 (pasos a y b, con el 3): descifra `/O` con la clave derivada
/// de la contraseña de propietario y obtiene la de usuario rellenada.
fn owner_to_user_password(params: &Params<'_>, padded_owner: &[u8; 32]) -> [u8; 32] {
    let mut digest = Md5::digest(padded_owner);
    if params.revision >= 3 {
        for _ in 0..50 {
            digest = Md5::digest(digest);
        }
    }
    let key = &digest[..params.key_len];
    let mut value = params.owner[..32].to_vec();
    if params.revision == 2 {
        value = rc4(key, &value);
    } else {
        for round in (0..=19u8).rev() {
            value = rc4(&xor_key(key, round), &value);
        }
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&value);
    out
}

/// Contraseña truncada o completada con [`PAD`] hasta 32 bytes.
fn pad_password(password: &[u8]) -> [u8; 32] {
    let mut out = PAD;
    let len = password.len().min(32);
    out[..len].copy_from_slice(&password[..len]);
    out[len..].copy_from_slice(&PAD[..32 - len]);
    out
}

fn xor_key(key: &[u8], value: u8) -> Vec<u8> {
    key.iter().map(|byte| byte ^ value).collect()
}

/// Codificación de una contraseña de R2 a R4: Latin-1, con `?` para lo que no
/// cabe en un byte.
fn latin1(password: &str) -> Vec<u8> {
    password
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
        .collect()
}

// --- R5 y R6 (AES-256) ---

/// Algoritmo 2.A: comprueba la contraseña contra U y contra O y descifra
/// la clave del archivo de UE u OE.
fn authenticate_aes256(params: &Params<'_>, password: &[u8]) -> Option<(Vec<u8>, Auth)> {
    let user = &params.user[..48];
    let owner = &params.owner[..48];

    let hash = |salt: &[u8], udata: &[u8]| hash_aes256(params.revision, password, salt, udata);
    let (auth, intermediate, encrypted_key) = if hash(&user[32..40], &[])[..] == user[..32] {
        (Auth::User, hash(&user[40..48], &[]), params.user_key)
    } else if hash(&owner[32..40], user)[..] == owner[..32] {
        (Auth::Owner, hash(&owner[40..48], user), params.owner_key)
    } else {
        return None;
    };
    let key = aes_cbc_decrypt_raw(&intermediate, &[0; 16], &encrypted_key[..32])?;
    Some((key, auth))
}

/// Hash de las contraseñas: SHA-256 en R5 y algoritmo 2.B en R6. Devuelve 32
/// bytes.
fn hash_aes256(revision: u8, password: &[u8], salt: &[u8], udata: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(password);
    hasher.update(salt);
    hasher.update(udata);
    let mut k = hasher.finalize().to_vec();

    if revision >= 6 {
        let mut round = 0usize;
        loop {
            let block: Vec<u8> = [password, &k, udata].concat();
            let k1 = block.repeat(64);
            let mut iv = [0u8; 16];
            iv.copy_from_slice(&k[16..32]);
            // K siempre tiene al menos 32 bytes: la clave AES-128 es válida.
            let Some(e) = aes_cbc_encrypt_raw(&k[..16], &iv, &k1) else {
                break;
            };
            let selector = e[..16].iter().map(|&b| u32::from(b)).sum::<u32>() % 3;
            k = match selector {
                0 => Sha256::digest(&e).to_vec(),
                1 => Sha384::digest(&e).to_vec(),
                _ => Sha512::digest(&e).to_vec(),
            };
            round += 1;
            let last = e.last().map_or(0, |&b| usize::from(b));
            if round >= 64 && last + 32 <= round {
                break;
            }
        }
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&k[..32]);
    out
}

/// `SASLprep` (RFC 4013) sin el paso de comprobación: espacios no ASCII a
/// espacio, caracteres «sin significado» eliminados y normalización NFKC.
fn saslprep(password: &str) -> String {
    password
        .chars()
        .filter(|&c| !maps_to_nothing(c))
        .map(|c| if is_non_ascii_space(c) { ' ' } else { c })
        .nfkc()
        .collect()
}

/// RFC 3454, tabla B.1.
fn maps_to_nothing(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{1806}'
            | '\u{180B}'..='\u{180D}'
            | '\u{200B}'..='\u{200D}'
            | '\u{2060}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
    )
}

/// RFC 3454, tabla C.1.2 (sin U+200B, que B.1 ya elimina).
fn is_non_ascii_space(c: char) -> bool {
    matches!(
        c,
        '\u{00A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
        digits
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    #[test]
    fn password_padding() {
        assert_eq!(pad_password(b""), PAD);
        let padded = pad_password(b"abc");
        assert_eq!(&padded[..3], b"abc");
        assert_eq!(padded[3..], PAD[..29]);
        assert_eq!(pad_password(&[b'x'; 40]), [b'x'; 32]);
    }

    #[test]
    fn latin1_replaces_wide_characters() {
        assert_eq!(latin1("añ€"), b"a\xF1?");
    }

    #[test]
    fn saslprep_maps_spaces_and_removes_soft_hyphens() {
        // RFC 4013, sección 3.
        assert_eq!(saslprep("I\u{00AD}X"), "IX");
        assert_eq!(saslprep("user"), "user");
        assert_eq!(saslprep("\u{00AA}"), "a");
        assert_eq!(saslprep("\u{2168}"), "IX");
        assert_eq!(saslprep("a\u{00A0}b"), "a b");
    }

    #[test]
    fn object_key_lengths() {
        let id = ObjectId::new(7, 0);
        assert_eq!(object_key(&[1; 5], id, false).len(), 10);
        assert_eq!(object_key(&[1; 16], id, false).len(), 16);
        assert_ne!(
            object_key(&[1; 16], id, false),
            object_key(&[1; 16], id, true)
        );
        assert_ne!(
            object_key(&[1; 16], id, false),
            object_key(&[1; 16], ObjectId::new(7, 1), false)
        );
    }

    #[test]
    fn malformed_params_never_authenticate() {
        let params = Params {
            revision: 3,
            key_len: 16,
            owner: &[0; 10],
            user: &[0; 10],
            owner_key: &[],
            user_key: &[],
            permissions: 0,
            first_id: &[],
            encrypt_metadata: true,
        };
        assert!(!params.is_well_formed());
        assert_eq!(authenticate(&params, ""), None);
        let r6 = Params {
            revision: 6,
            key_len: 32,
            owner: &[0; 48],
            user: &[0; 48],
            ..params
        };
        assert!(!r6.is_well_formed());
        assert_eq!(authenticate(&r6, ""), None);
    }

    // Vectores calculados con la implementación independiente de
    // `tests/fixtures/generate.py` (Python, hashlib y OpenSSL; contrastada
    // con poppler).

    const FIRST_ID: &str = "2d6fb3231d25eda9d885638257828542";
    const PERMISSIONS: u32 = 0xFFFF_F0C0;

    struct Vector {
        revision: u8,
        key_len: usize,
        encrypt_metadata: bool,
        owner: &'static str,
        user: &'static str,
        owner_key: &'static str,
        user_key: &'static str,
        key: &'static str,
    }

    /// Comprueba qué contraseñas abren el vector y con qué clave.
    fn check(vector: &Vector, accepted: &[(&str, Auth)], rejected: &[&str]) {
        let (owner, user) = (hex(vector.owner), hex(vector.user));
        let (owner_key, user_key) = (hex(vector.owner_key), hex(vector.user_key));
        let first_id = hex(FIRST_ID);
        let params = Params {
            revision: vector.revision,
            key_len: vector.key_len,
            owner: &owner,
            user: &user,
            owner_key: &owner_key,
            user_key: &user_key,
            permissions: PERMISSIONS,
            first_id: &first_id,
            encrypt_metadata: vector.encrypt_metadata,
        };
        assert!(params.is_well_formed());
        for &(password, auth) in accepted {
            assert_eq!(
                authenticate(&params, password).map(|found| (found.key, found.auth)),
                Some((hex(vector.key), auth)),
                "R{} {password:?}",
                vector.revision
            );
        }
        for &password in rejected {
            assert_eq!(authenticate(&params, password), None, "{password:?}");
        }
    }

    #[test]
    fn revision_2_rc4_40() {
        let vector = Vector {
            revision: 2,
            key_len: 5,
            encrypt_metadata: true,
            owner: "c92422687facee686e373f10b5c7d04738053152f7e2ee30e11c69ec442576ab",
            user: "b55c2b332fdd3258e7322f4eab446b9a9574c520806406d73fba7a4f59152da4",
            owner_key: "",
            user_key: "",
            key: "f6ac790632",
        };
        check(
            &vector,
            &[("", Auth::User), ("owner", Auth::Owner)],
            &["user"],
        );
    }

    #[test]
    fn revision_3_rc4_128_and_56() {
        let vector = Vector {
            revision: 3,
            key_len: 16,
            encrypt_metadata: true,
            owner: "0ba3835f88f90388e74e54584125ce142be0de24c6b0d37746e075b891756671",
            user: "2c6172b13ea9cac907774937cd17358978995ffd0edcc840ec24fd961c88062d",
            owner_key: "",
            user_key: "",
            key: "7a4c9a5cb1dcded2e4fd5438b6d0fe71",
        };
        check(
            &vector,
            &[("user", Auth::User), ("owner", Auth::Owner)],
            &["", "User", "owner "],
        );

        // Sin contraseña de propietario: la de usuario hace de ambas.
        let vector = Vector {
            revision: 3,
            key_len: 7,
            encrypt_metadata: true,
            owner: "0df1429cbcaf33f0447ccd99ee719f09bc2e5e1af530cf85a88e15c451bfec38",
            user: "1767cb65f8848dc6b6b40fe94b6fe993b0bef093190fb44b9f096c27a25f856b",
            owner_key: "",
            user_key: "",
            key: "7f8c977a3bf70c",
        };
        check(&vector, &[("user", Auth::User)], &["", "owner"]);
    }

    #[test]
    fn revision_4_without_encrypted_metadata() {
        let vector = Vector {
            revision: 4,
            key_len: 16,
            encrypt_metadata: false,
            owner: "566fa873ee33c797cd3b904fdadf814afa34df9a38f6ed41b984e2c6da2aa6f5",
            user: "cfcdaf2e79592f77cabf54e1715cb8c0a371b40ea82ca3a5cf4a97e344909e77",
            owner_key: "",
            user_key: "",
            key: "b10d51b5f3f4d3db0a3999804f9236b7",
        };
        check(&vector, &[("", Auth::User), ("owner", Auth::Owner)], &["x"]);
    }

    #[test]
    fn revision_5_sha256() {
        let vector = Vector {
            revision: 5,
            key_len: 32,
            encrypt_metadata: true,
            owner: "b54f936f0f4551ab26c7eca3ca09f9cf61c812be3cb386182cd40a0461c6b9ac\
                    4a06f5999f3171c2e158a184dd88415c",
            user: "1ae2809ca69e713dc1103aa534caac77dcc900dc02df26488e8f13a95e76bb7a\
                   a3e6f57d9d6dc6789606187fcd6f8db2",
            owner_key: "3972e0484a0d052060d5f87b34cc4e7fd03a037455f4ebc920827707f1cae826",
            user_key: "d1df6d6e316cc1fc2dd3183cd8622ceffab99038411ee1e43cf437b376c02a1a",
            key: "84ace90cbc78580b55c4941610d2f21a4f43388763bd485505ef9887174c4c6d",
        };
        check(
            &vector,
            &[("user", Auth::User), ("owner", Auth::Owner)],
            &["", "use"],
        );
    }

    #[test]
    fn revision_6_with_saslprep() {
        let vector = Vector {
            revision: 6,
            key_len: 32,
            encrypt_metadata: true,
            owner: "4284b87633db6e56ec7195919d34a662dbff5231f3409aa4b07c26ad36b8cbaf\
                    6f910cd3e61ec7fa462e7f7e3f010825",
            user: "b269fb126b39b3835639c32bbea8c58f8f66da07355db9a7401fc0bf3b14f26a\
                   306475172c1d15efbbcb647c454bde05",
            owner_key: "ef656b0c9b96b9398728f37ed3f9dc8848cb5c7b3acb598f4fe5906ba6170c84",
            user_key: "cbd2b6d5cc70b87daa0c6ed4884f134a7747cca7bf4aef2122e8d2239e7c3ac6",
            key: "ba16853f9615105dfb3db82a0a0cd13e569f3d5eb7b81e400ce2e0293d55553f",
        };
        check(
            &vector,
            &[
                ("contraseña", Auth::User),
                // Guion blando (eliminado) y ñ descompuesta (NFKC la compone).
                ("contra\u{AD}sen\u{303}a", Auth::User),
                ("owner", Auth::Owner),
            ],
            &["", "contrasena"],
        );
    }

    #[test]
    fn revision_6_hash() {
        assert_eq!(
            hash_aes256(6, b"abc", &[0; 8], &[]).to_vec(),
            hex("266f0dadc76daff6faaa16a08c50e86a45ef4c7fda6221731af4d5f3fae59fc4")
        );
        let salt: Vec<u8> = (0..8).collect();
        assert_eq!(
            hash_aes256(6, b"abc", &salt, &[0; 48]).to_vec(),
            hex("804901bc8e453468dbecc987a958b2c34ac6db8e99e7e05b589af76c96655c70")
        );
    }
}
