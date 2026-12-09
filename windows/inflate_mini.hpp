#pragma once

#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <vector>

namespace puff {

inline uint32_t crc32_compute(const uint8_t* data, size_t len) {
    uint32_t crc = 0xFFFFFFFFu;
    for (size_t i = 0; i < len; ++i) {
        crc ^= data[i];
        for (int b = 0; b < 8; ++b) {
            uint32_t mask = static_cast<uint32_t>(-static_cast<int32_t>(crc & 1u));
            crc = (crc >> 1) ^ (0xEDB88320u & mask);
        }
    }
    return ~crc;
}

struct HuffTable {
    std::array<uint16_t, 16> count{};
    std::array<uint16_t, 288> symbol{};

    bool build(const uint8_t* lengths, int num) {
        count.fill(0);
        for (int i = 0; i < num; ++i) {
            if (lengths[i] > 15) return false;
            count[lengths[i]]++;
        }
        if (count[0] == static_cast<uint16_t>(num)) return true;

        int left = 1;
        for (int len = 1; len <= 15; ++len) {
            left <<= 1;
            left -= count[len];
            if (left < 0) return false;
        }

        std::array<uint16_t, 16> offs{};
        offs[1] = 0;
        for (int len = 1; len < 15; ++len) {
            offs[len + 1] = static_cast<uint16_t>(offs[len] + count[len]);
        }
        for (int sym = 0; sym < num; ++sym) {
            if (lengths[sym] != 0) {
                symbol[offs[lengths[sym]]++] = static_cast<uint16_t>(sym);
            }
        }
        return true;
    }
};

class BitReader {
public:
    BitReader(const uint8_t* src, size_t len) : src_(src), len_(len) {}

    bool bits(int need, uint32_t& out) {
        uint64_t val = bitbuf_;
        while (bitcnt_ < need) {
            if (pos_ >= len_) return false;
            val |= static_cast<uint64_t>(src_[pos_++]) << bitcnt_;
            bitcnt_ += 8;
        }
        out = static_cast<uint32_t>(val & ((1ULL << need) - 1ULL));
        bitbuf_ = val >> need;
        bitcnt_ -= need;
        return true;
    }

    void align_byte() {
        bitbuf_ = 0;
        bitcnt_ = 0;
    }

    bool read_bytes(uint8_t* dst, size_t n) {
        if (pos_ + n > len_) return false;
        if (n > 0) std::memcpy(dst, src_ + pos_, n);
        pos_ += n;
        return true;
    }

    bool decode(const HuffTable& h, int& out_sym) {
        int code = 0;
        int first = 0;
        int index = 0;
        for (int len = 1; len <= 15; ++len) {
            uint32_t bit = 0;
            if (!bits(1, bit)) return false;
            code |= static_cast<int>(bit);
            int cnt = h.count[len];
            if (code - cnt < first) {
                out_sym = h.symbol[index + (code - first)];
                return true;
            }
            index += cnt;
            first += cnt;
            first <<= 1;
            code <<= 1;
        }
        return false;
    }

private:
    const uint8_t* src_;
    size_t len_;
    size_t pos_ = 0;
    uint64_t bitbuf_ = 0;
    int bitcnt_ = 0;
};

inline bool decode_codes(
    BitReader& br,
    const HuffTable& lencode,
    const HuffTable& distcode,
    std::vector<uint8_t>& out
) {
    static const uint16_t lens[29] = {
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
        35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258
    };
    static const uint8_t lext[29] = {
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
        3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0
    };
    static const uint16_t dists[30] = {
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
        257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
        8193, 12289, 16385, 24577
    };
    static const uint8_t dext[30] = {
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
        7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13
    };

    while (true) {
        int sym = 0;
        if (!br.decode(lencode, sym)) return false;
        if (sym < 256) {
            out.push_back(static_cast<uint8_t>(sym));
        } else if (sym == 256) {
            return true;
        } else {
            sym -= 257;
            if (sym < 0 || sym >= 29) return false;
            uint32_t extra = 0;
            if (!br.bits(lext[sym], extra)) return false;
            size_t length = lens[sym] + extra;

            int dsym = 0;
            if (!br.decode(distcode, dsym)) return false;
            if (dsym < 0 || dsym >= 30) return false;
            uint32_t dextra = 0;
            if (!br.bits(dext[dsym], dextra)) return false;
            size_t dist = dists[dsym] + dextra;
            if (dist > out.size()) return false;

            size_t base = out.size() - dist;
            for (size_t i = 0; i < length; ++i) {
                out.push_back(out[base + i]);
            }
        }
    }
}

inline bool inflate_raw(
    const uint8_t* src,
    size_t src_len,
    size_t expected_size,
    std::vector<uint8_t>& out
) {
    out.clear();
    out.reserve(expected_size);
    BitReader br(src, src_len);

    uint32_t last = 0;
    do {
        uint32_t type = 0;
        if (!br.bits(1, last) || !br.bits(2, type)) return false;
        if (type == 0) {
            br.align_byte();
            uint8_t hdr[4];
            if (!br.read_bytes(hdr, 4)) return false;
            uint16_t len = static_cast<uint16_t>(hdr[0] | (hdr[1] << 8));
            uint16_t nlen = static_cast<uint16_t>(hdr[2] | (hdr[3] << 8));
            if (static_cast<uint16_t>(~len) != nlen) return false;
            size_t cur = out.size();
            out.resize(cur + len);
            if (!br.read_bytes(out.data() + cur, len)) return false;
        } else if (type == 1) {
            uint8_t lengths[288];
            int i = 0;
            for (; i < 144; ++i) lengths[i] = 8;
            for (; i < 256; ++i) lengths[i] = 9;
            for (; i < 280; ++i) lengths[i] = 7;
            for (; i < 288; ++i) lengths[i] = 8;
            HuffTable lencode, distcode;
            if (!lencode.build(lengths, 288)) return false;
            uint8_t dlengths[30];
            std::memset(dlengths, 5, sizeof(dlengths));
            if (!distcode.build(dlengths, 30)) return false;
            if (!decode_codes(br, lencode, distcode, out)) return false;
        } else if (type == 2) {
            uint32_t nlen = 0, ndist = 0, ncode = 0;
            if (!br.bits(5, nlen) || !br.bits(5, ndist) || !br.bits(4, ncode)) return false;
            nlen += 257;
            ndist += 1;
            ncode += 4;
            if (nlen > 286 || ndist > 30) return false;

            static const int order[19] = {
                16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15
            };
            uint8_t clen[19] = {0};
            for (uint32_t idx = 0; idx < ncode; ++idx) {
                uint32_t v = 0;
                if (!br.bits(3, v)) return false;
                clen[order[idx]] = static_cast<uint8_t>(v);
            }
            HuffTable codehuff;
            if (!codehuff.build(clen, 19)) return false;

            uint8_t lengths[286 + 30] = {0};
            uint32_t total = nlen + ndist;
            uint32_t idx = 0;
            while (idx < total) {
                int sym = 0;
                if (!br.decode(codehuff, sym)) return false;
                if (sym < 16) {
                    lengths[idx++] = static_cast<uint8_t>(sym);
                } else {
                    uint8_t fill = 0;
                    uint32_t rep = 0;
                    if (sym == 16) {
                        if (idx == 0) return false;
                        fill = lengths[idx - 1];
                        if (!br.bits(2, rep)) return false;
                        rep += 3;
                    } else if (sym == 17) {
                        if (!br.bits(3, rep)) return false;
                        rep += 3;
                    } else if (sym == 18) {
                        if (!br.bits(7, rep)) return false;
                        rep += 11;
                    } else {
                        return false;
                    }
                    if (idx + rep > total) return false;
                    while (rep-- > 0) lengths[idx++] = fill;
                }
            }
            HuffTable lencode, distcode;
            if (!lencode.build(lengths, static_cast<int>(nlen))) return false;
            if (!distcode.build(lengths + nlen, static_cast<int>(ndist))) return false;
            if (!decode_codes(br, lencode, distcode, out)) return false;
        } else {
            return false;
        }
    } while (last == 0);

    return out.size() == expected_size;
}

}  // namespace puff
