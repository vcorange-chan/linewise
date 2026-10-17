//! 句规范化哈希与公共域缓存键构造（ADR-U0-07 缓存键五元组）。
//!
//! 句规范化规则集 v1（`NORMALIZE_ALGO_VERSION` 进键——规则升级＝版本 +1＝
//! 新键空间、旧缓存自然失效）：
//! 1. 去首尾 Unicode 空白（含全角空格 U+3000）；
//! 2. 全半角归一：全角 ASCII/标点 U+FF01–U+FF5E → 半角（−0xFEE0）、
//!    全角空格 U+3000 → U+0020（句内亦归一）；
//! 3. CJK 标点归一：半角 CJK 标点 U+FF61–FF64 → 全角对应（。」「、）。
//!
//! 不做（增补即 v2 新键空间）：NFC 组合符折叠、简繁转换、半角片假名折叠
//! （含浊点合并）。摘要＝SHA-256（内置实现，零依赖、跨平台确定）。
//! 公共域键 context 恒 `None`（冻结条款）——一律经
//! [`public_cache_key`] 构造（编译时约定）。

use crate::cache::TranslationCacheKey;

/// 句规范化算法版本（进缓存键；规则集 v1）。
pub const NORMALIZE_ALGO_VERSION: u32 = 1;

/// 单字符归一映射（规则 2/3；规则 1 的 trim 在句子级处理）。
fn map_char(c: char) -> char {
    match c {
        '\u{3000}' => ' ',                                              // 全角空格 → 半角
        '\u{FF01}'..='\u{FF5E}' => ((c as u32 - 0xFEE0) as u8) as char, // 全角 ASCII/标点 → 半角
        '\u{FF61}' => '。',
        '\u{FF62}' => '「',
        '\u{FF63}' => '」',
        '\u{FF64}' => '、',
        other => other,
    }
}

/// 句规范化（规则集 v1，见模块文档）。同句异形（首尾空白/全半角/半角 CJK
/// 标点差异）归一到同一形态。
pub fn normalize_sentence(input: &str) -> String {
    input.trim().chars().map(map_char).collect()
}

/// 句规范化哈希：normalize 后 UTF-8 字节的 SHA-256 hex（64 字符）。
pub fn sentence_hash(sentence: &str) -> String {
    hex(&sha256(normalize_sentence(sentence).as_bytes()))
}

/// 原始字节指纹，不进行文本归一化；供材料与响应证据寻址。
pub fn content_hash(bytes: &[u8]) -> String {
    hex(&sha256(bytes))
}

/// 公共域缓存键（五元组；context 恒 `None` 冻结条款，算法版本自动盖章）。
pub fn public_cache_key(src_lang: &str, tgt_lang: &str, sentence: &str) -> TranslationCacheKey {
    TranslationCacheKey::public_key(
        NORMALIZE_ALGO_VERSION,
        src_lang.to_string(),
        tgt_lang.to_string(),
        sentence_hash(sentence),
    )
}

/// SHA-256 压缩轮常量（FIPS 180-4）。
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 初始哈希（FIPS 180-4）。
const H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// 单块压缩（`block.len() == 64`）。
fn sha256_compress(h: &mut [u32; 8], block: &[u8]) {
    debug_assert_eq!(block.len(), 64);
    let mut w = [0u32; 64];
    for (i, word) in block.chunks_exact(4).enumerate() {
        w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = hh
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        hh = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (hi, val) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
        *hi = hi.wrapping_add(val);
    }
}

/// SHA-256（流式填充：整块直压＋64 字节栈上尾部，零堆分配）。
fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = H0;
    let mut chunks = data.chunks_exact(64);
    for block in chunks.by_ref() {
        sha256_compress(&mut h, block);
    }
    // 尾部填充：0x80 + 0 填充 + 64 位大端比特长度（<=55 余量单块、否则双块）
    let rest = chunks.remainder();
    let mut tail = [0u8; 64];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let bit_len = (data.len() as u64).wrapping_mul(8);
    if rest.len() < 56 {
        tail[56..64].copy_from_slice(&bit_len.to_be_bytes());
        sha256_compress(&mut h, &tail);
    } else {
        sha256_compress(&mut h, &tail);
        let mut second = [0u8; 64];
        second[56..64].copy_from_slice(&bit_len.to_be_bytes());
        sha256_compress(&mut h, &second);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_reference_vectors() {
        // FIPS/NIST 参考向量＋跨块/尾部两种填充形态（向量由独立实现核对）
        let cases: [(&[u8], &str); 7] = [
            (
                b"",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                b"abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            // 余量恰 56：0x80+长度放不下 → 双块尾部
            (
                &[b'a'; 56][..],
                "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
            ),
            (
                &[b'a'; 63][..],
                "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34",
            ),
            // 整块无余量：纯填充块
            (
                &[b'a'; 64][..],
                "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
            ),
            // 整块+55 余量（单块尾部边界）
            (
                &[b'a'; 119][..],
                "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb",
            ),
            // 多块长输入
            (
                &[b'x'; 1000][..],
                "44f8354494a5ba03ba1792a8d3e9c534c47a9181980fde7a3f44b06ef2ae7c7f",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(hex(&sha256(input)), expected, "len={}", input.len());
        }
    }

    #[test]
    fn normalize_applies_v1_rule_set() {
        // 规则 1：首尾 Unicode 空白（含全角空格）
        assert_eq!(normalize_sentence("  Hello world  "), "Hello world");
        assert_eq!(
            normalize_sentence("\u{3000}\u{3000}句首尾\u{3000}"),
            "句首尾"
        );
        // 规则 2：全角 ASCII/标点 → 半角（FF01..FF5E）
        assert_eq!(
            normalize_sentence("Ｈｅｌｌｏ Ｗｏｒｌｄ１２３！？"),
            "Hello World123!?"
        );
        // 句内全角空格 → 半角空格（trim 不触及句内）
        assert_eq!(normalize_sentence("a\u{3000}b"), "a b");
        // 规则 3：半角 CJK 标点 → 全角
        assert_eq!(
            normalize_sentence("終わった｡｢本｣､そう"),
            "終わった。「本」、そう"
        );
        // 不动内容：既半角形态原样；。（CJK 规范形，不在 FF01..FF5E）保留
        assert_eq!(normalize_sentence("Hello! 123."), "Hello! 123.");
        assert_eq!(
            normalize_sentence("你好，世界。"),
            "你好,世界。",
            "，(FF0C) 在 FF01..FF5E 内 → 半角逗号；。保留"
        );
    }

    #[test]
    fn same_sentence_variant_forms_share_hash_and_key() {
        // 同句异形 → 同哈希、同公共键（保命中率：ADR-U0-07 冻结条款动机）
        let forms = [
            "The quick brown fox jumps over the lazy dog.",
            "  The quick brown fox jumps over the lazy dog.  ",
            "Ｔｈｅ ｑｕｉｃｋ ｂｒｏｗｎ ｆｏｘ ｊｕｍｐｓ ｏｖｅｒ ｔｈｅ ｌａｚｙ ｄｏｇ．",
        ];
        let hashes: Vec<String> = forms.iter().map(|s| sentence_hash(s)).collect();
        assert!(
            hashes.windows(2).all(|pair| pair[0] == pair[1]),
            "同句异形必须同哈希: {hashes:?}"
        );
        let key = public_cache_key("en", "zh-CN", forms[0]);
        for variant in &forms[1..] {
            assert_eq!(public_cache_key("en", "zh-CN", variant), key);
        }
        // 哈希形态：64 位 hex 摘要
        assert_eq!(key.sentence_hash.len(), 64);
        assert!(key.sentence_hash.bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn public_cache_key_is_versioned_context_free_and_discriminating() {
        let key = public_cache_key("en", "zh-CN", "Hello.");
        // 冻结条款：公共域 context 恒 None
        assert_eq!(key.context, None);
        // 算法版本进键（升级即新键空间）
        assert_eq!(key.normalize_algo_version, NORMALIZE_ALGO_VERSION);
        // 键任一分量变 → 必不命中（ADR-U0-07 命中判据）
        assert_ne!(public_cache_key("en", "zh-TW", "Hello."), key);
        assert_ne!(public_cache_key("ja", "zh-CN", "Hello."), key);
        assert_ne!(
            public_cache_key("en", "zh-CN", "Hello!"),
            key,
            "句内容变必不命中"
        );
    }
}
