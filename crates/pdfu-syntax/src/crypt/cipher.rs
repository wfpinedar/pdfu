//! Cifrados de PDF (§7.6.3): RC4, propio, y AES en modo CBC sobre el cifrado
//! de bloque de `RustCrypto` (ver ADR 0007).

use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use aes::{Aes128, Aes256, Block};

const BLOCK: usize = 16;

/// RC4: el mismo proceso cifra y descifra. Una clave vacía deja los datos
/// igual (no ocurre con claves derivadas por la norma).
pub(crate) fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    if key.is_empty() {
        return data.to_vec();
    }
    let mut state = [0u8; 256];
    for (slot, value) in state.iter_mut().zip(0..=u8::MAX) {
        *slot = value;
    }
    let mut j = 0u8;
    for i in 0..state.len() {
        j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
        state.swap(i, usize::from(j));
    }

    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|&byte| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(state[usize::from(i)]);
            state.swap(usize::from(i), usize::from(j));
            let index = state[usize::from(i)].wrapping_add(state[usize::from(j)]);
            byte ^ state[usize::from(index)]
        })
        .collect()
}

/// Cifrado de bloque AES de 128 o 256 bits.
enum Aes {
    Aes128(Box<Aes128>),
    Aes256(Box<Aes256>),
}

impl Aes {
    fn new(key: &[u8]) -> Option<Self> {
        match key.len() {
            16 => Aes128::new_from_slice(key)
                .ok()
                .map(|cipher| Self::Aes128(Box::new(cipher))),
            32 => Aes256::new_from_slice(key)
                .ok()
                .map(|cipher| Self::Aes256(Box::new(cipher))),
            _ => None,
        }
    }

    fn decrypt_block(&self, block: &mut Block) {
        match self {
            Self::Aes128(cipher) => cipher.decrypt_block(block),
            Self::Aes256(cipher) => cipher.decrypt_block(block),
        }
    }

    fn encrypt_block(&self, block: &mut Block) {
        match self {
            Self::Aes128(cipher) => cipher.encrypt_block(block),
            Self::Aes256(cipher) => cipher.encrypt_block(block),
        }
    }
}

/// Descifra en CBC sin quitar relleno. Si `data` no es múltiplo de 16, el
/// bloque final incompleto se descarta. `None` si la clave no es de 16 o 32
/// bytes.
pub(crate) fn aes_cbc_decrypt_raw(key: &[u8], iv: &[u8; BLOCK], data: &[u8]) -> Option<Vec<u8>> {
    let cipher = Aes::new(key)?;
    let (blocks, _) = data.as_chunks::<BLOCK>();
    let mut previous = *iv;
    let mut out = Vec::with_capacity(blocks.len() * BLOCK);
    for chunk in blocks {
        let mut block = Block::from(*chunk);
        cipher.decrypt_block(&mut block);
        out.extend(block.iter().zip(previous).map(|(byte, mask)| byte ^ mask));
        previous = *chunk;
    }
    Some(out)
}

/// Cifra en CBC sin relleno (`data` debe ser múltiplo de 16; lo que sobre se
/// ignora). Solo lo usa el hash de las contraseñas R6.
pub(crate) fn aes_cbc_encrypt_raw(key: &[u8], iv: &[u8; BLOCK], data: &[u8]) -> Option<Vec<u8>> {
    let cipher = Aes::new(key)?;
    let (blocks, _) = data.as_chunks::<BLOCK>();
    let mut previous = *iv;
    let mut out = Vec::with_capacity(blocks.len() * BLOCK);
    for chunk in blocks {
        let mut input = [0u8; BLOCK];
        for ((slot, byte), mask) in input.iter_mut().zip(chunk).zip(previous) {
            *slot = byte ^ mask;
        }
        let mut block = Block::from(input);
        cipher.encrypt_block(&mut block);
        previous.copy_from_slice(&block);
        out.extend_from_slice(&block);
    }
    Some(out)
}

/// Descifra datos de un string o stream cifrados con AES (§7.6.3.1): los 16
/// primeros bytes son el vector de inicialización y el final lleva relleno
/// PKCS#7.
///
/// Tolerante como los lectores habituales: menos de 16 bytes da un resultado
/// vacío, un bloque incompleto al final se descarta y un relleno inválido se
/// deja en los datos. `None` si la clave no es de 16 o 32 bytes.
pub(crate) fn aes_decrypt(key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let Some((iv, encrypted)) = data.split_first_chunk::<BLOCK>() else {
        return Aes::new(key).map(|_| Vec::new());
    };
    let mut plain = aes_cbc_decrypt_raw(key, iv, encrypted)?;
    if let Some(&pad) = plain.last() {
        let pad_len = usize::from(pad);
        let valid = (1..=BLOCK).contains(&pad_len)
            && pad_len <= plain.len()
            && plain[plain.len() - pad_len..].iter().all(|&b| b == pad);
        if valid {
            plain.truncate(plain.len() - pad_len);
        }
    }
    Some(plain)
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
    fn rc4_known_vectors() {
        // Vectores clásicos de RC4.
        assert_eq!(rc4(b"Key", b"Plaintext"), hex("BBF316E8D940AF0AD3"));
        assert_eq!(rc4(b"Wiki", b"pedia"), hex("1021BF0420"));
        assert_eq!(
            rc4(b"Secret", b"Attack at dawn"),
            hex("45A01F645FC35B383552544B9BF5")
        );
    }

    #[test]
    fn rc4_rfc_6229_keystream() {
        // RFC 6229: flujo de clave (cifrar ceros) en el offset 0.
        let zeros = [0u8; 16];
        assert_eq!(
            rc4(&hex("0102030405"), &zeros),
            hex("b2396305f03dc027ccc3524a0a1118a8")
        );
        assert_eq!(
            rc4(&hex("0102030405060708090a0b0c0d0e0f10"), &zeros),
            hex("9ac7cc9a609d1ef7b2932899cde41b97")
        );
    }

    #[test]
    fn rc4_is_its_own_inverse() {
        let data = b"datos de un stream cualquiera";
        assert_eq!(rc4(b"clave", &rc4(b"clave", data)), data);
        assert_eq!(rc4(b"", data), data);
    }

    #[test]
    fn aes_fips_197_single_blocks() {
        let plain = hex("00112233445566778899aabbccddeeff");
        let iv = [0u8; 16];
        // Con IV cero, CBC de un bloque es el cifrado de bloque puro.
        assert_eq!(
            aes_cbc_encrypt_raw(&hex("000102030405060708090a0b0c0d0e0f"), &iv, &plain).unwrap(),
            hex("69c4e0d86a7b0430d8cdb78070b4c55a")
        );
        assert_eq!(
            aes_cbc_encrypt_raw(
                &hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"),
                &iv,
                &plain
            )
            .unwrap(),
            hex("8ea2b7ca516745bfeafc49904b496089")
        );
    }

    #[test]
    fn aes_cbc_matches_nist_and_openssl() {
        // NIST SP 800-38A, F.2.1 (CBC-AES128), dos primeros bloques.
        let key = hex("2b7e151628aed2a6abf7158809cf4f3c");
        let iv: [u8; 16] = hex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let plain = hex("6bc1bee22e409f96e93d7e117393172a ae2d8a571e03ac9c9eb76fac45af8e51");
        let encrypted = hex("7649abac8119b246cee98e9b12e9197d 5086cb9b507219ee95db113a917678b2");
        assert_eq!(aes_cbc_encrypt_raw(&key, &iv, &plain).unwrap(), encrypted);
        assert_eq!(aes_cbc_decrypt_raw(&key, &iv, &encrypted).unwrap(), plain);

        // `openssl enc -aes-128-cbc -K 0001…0f -iv 0 -nopad` de "0123456789abcdef".
        let key = hex("000102030405060708090a0b0c0d0e0f");
        assert_eq!(
            aes_cbc_encrypt_raw(&key, &[0; 16], b"0123456789abcdef").unwrap(),
            hex("281567ab2f4cf0d73d3198225b8b8393")
        );
    }

    #[test]
    fn aes_pdf_data_with_iv_and_padding() {
        let key = hex("000102030405060708090a0b0c0d0e0f");
        let iv = [7u8; 16];
        // "hola" + 12 bytes de relleno PKCS#7.
        let mut padded = b"hola".to_vec();
        padded.extend([12u8; 12]);
        let mut data = iv.to_vec();
        data.extend(aes_cbc_encrypt_raw(&key, &iv, &padded).unwrap());
        assert_eq!(aes_decrypt(&key, &data).unwrap(), b"hola");

        // Un bloque completo de relleno.
        let mut data = iv.to_vec();
        data.extend(aes_cbc_encrypt_raw(&key, &iv, &[16u8; 16]).unwrap());
        assert_eq!(aes_decrypt(&key, &data).unwrap(), b"");
    }

    #[test]
    fn aes_tolerates_damaged_data() {
        let key = hex("000102030405060708090a0b0c0d0e0f");
        // Menos de un IV.
        assert_eq!(aes_decrypt(&key, b"corto").unwrap(), b"");
        // Relleno inválido: se conserva todo.
        let iv = [0u8; 16];
        let block = *b"sin relleno 1234";
        let mut data = iv.to_vec();
        data.extend(aes_cbc_encrypt_raw(&key, &iv, &block).unwrap());
        assert_eq!(aes_decrypt(&key, &data).unwrap(), block);
        // Bloque final incompleto: se descarta.
        data.extend_from_slice(b"xyz");
        assert_eq!(aes_decrypt(&key, &data).unwrap(), block);
        // Clave de longitud imposible.
        assert_eq!(aes_decrypt(b"12345", &data), None);
    }
}
