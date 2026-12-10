// rebirth_addr.cpp - see rebirth_addr.h. MIT licence.
#include "rebirth_addr.h"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <intrin.h>
#include <tmmintrin.h>  // SSSE3 (every CPU that runs the game has it: the game needs AVX)

#include <algorithm>
#ifdef REBIRTH_ADDR_PROFILE
#include <cstdio>
#endif
#include <cstring>
#include <string>
#include <utility>
#include <vector>

namespace REBIRTH_ADDR_NAMESPACE {
namespace {

enum class Kind : uint8_t { Function, Code, Global, Table };

struct BuildId {
    const char* name;
    uint32_t stamp, size_of_image, text_vsize;
};
struct Entry {
    const char* name;
    Kind kind;
    const char* rule;
};
#include "rebirth_addr_rules.inc"
static const BuildId kBuilds[] = {
    {"steam-1.005", 0x6A16CED2, 0x99D9000, 0x5566102},
    {"epic-1.005", 0x6A176A26, 0x99D9000, 0x556629E},
};

constexpr size_t kEntryCount = sizeof(kEntries) / sizeof(kEntries[0]);

// ---------------------------------------------------------------------------------------------
// Patterns: "48 8B ?? 05&C7" (hex byte, ?? any byte, value&mask)

struct Pattern {
    std::vector<uint8_t> val, mask;
    bool ok = false;
    size_t size() const { return val.size(); }
};

int hexval(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

bool hexbyte(const char*& s, const char* end, uint8_t& out) {
    if (end - s < 2) return false;
    int hi = hexval(s[0]);
    int lo = hi < 0 ? -1 : hexval(s[1]);
    if (lo < 0) return false;
    out = static_cast<uint8_t>(hi * 16 + lo);
    s += 2;
    return true;
}

Pattern parse_pattern(const char* s, const char* end = nullptr) {
    Pattern p;
    if (!s) return p;
    if (!end) end = s + std::strlen(s);
    while (s < end) {
        if (*s == ' ') { ++s; continue; }
        if (p.val.size() >= 256) return p;
        uint8_t v = 0, m = 0xFF;
        if (*s == '?') {
            m = 0;
            ++s;
            if (s < end && *s == '?') ++s;
        } else {
            if (!hexbyte(s, end, v)) return p;
            if (s < end && *s == '&') {
                ++s;
                if (!hexbyte(s, end, m)) return p;
                v &= m;
            }
        }
        if (s < end && *s != ' ') return p;
        p.val.push_back(v);
        p.mask.push_back(m);
    }
    p.ok = !p.val.empty();
    return p;
}

bool has_anchor(const Pattern& p) {
    for (size_t j = 0; j + 1 < p.size(); ++j)
        if (p.mask[j] == 0xFF && p.mask[j + 1] == 0xFF) return true;
    return false;
}

// ---------------------------------------------------------------------------------------------
// The bound module

struct Section {
    uint32_t lo = 0, hi = 0;
};

struct Module {
    uintptr_t base = 0;
    uint32_t size = 0;
    uint32_t stamp = 0;
    Section text, rdata, data;
    const RUNTIME_FUNCTION* pdata = nullptr;
    size_t pdata_n = 0;
    Build build = Build::Unknown;
    bool ready = false;
    std::vector<std::pair<uint32_t, uint32_t>> frags;  // (root begin, fragment index), sorted
    bool frags_ready = false;
};

constexpr size_t kSlots = kEntryCount ? kEntryCount : 1;

struct Cache {
    bool done = false;
    uintptr_t addr[kSlots] = {};
    Status status[kSlots] = {};
    const char* detail[kSlots] = {};
    double ms = 0;
};

Module g_mod;
Cache g_cache;
SRWLOCK g_lock = SRWLOCK_INIT;

void load(uintptr_t base) {
    Module m;
    m.base = base;
    auto dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (base && dos->e_magic == IMAGE_DOS_SIGNATURE) {
        auto nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(base + dos->e_lfanew);
        if (nt->Signature == IMAGE_NT_SIGNATURE &&
            nt->OptionalHeader.Magic == IMAGE_NT_OPTIONAL_HDR64_MAGIC) {
            m.size = nt->OptionalHeader.SizeOfImage;
            m.stamp = nt->FileHeader.TimeDateStamp;
            auto sec = IMAGE_FIRST_SECTION(nt);
            for (WORD i = 0; i < nt->FileHeader.NumberOfSections; ++i) {
                Section s{sec[i].VirtualAddress, sec[i].VirtualAddress + sec[i].Misc.VirtualSize};
                if (std::memcmp(sec[i].Name, ".text\0\0", 6) == 0) m.text = s;
                else if (std::memcmp(sec[i].Name, ".rdata\0", 7) == 0) m.rdata = s;
                else if (std::memcmp(sec[i].Name, ".data\0\0", 6) == 0) m.data = s;
            }
            const auto& ex = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXCEPTION];
            if (ex.VirtualAddress && ex.Size && ex.VirtualAddress + ex.Size <= m.size) {
                m.pdata = reinterpret_cast<const RUNTIME_FUNCTION*>(base + ex.VirtualAddress);
                m.pdata_n = ex.Size / sizeof(RUNTIME_FUNCTION);
            }
            for (size_t i = 0; i < sizeof(kBuilds) / sizeof(kBuilds[0]); ++i) {
                const BuildId& b = kBuilds[i];
                if (b.stamp == m.stamp && b.size_of_image == m.size && b.text_vsize == m.text.hi - m.text.lo)
                    m.build = static_cast<Build>(i + 1);
            }
        }
    }
    m.ready = true;
    g_mod = std::move(m);
    g_cache = Cache();
}

Module& mod() {
    if (!g_mod.ready) load(reinterpret_cast<uintptr_t>(GetModuleHandleW(nullptr)));
    return g_mod;
}

const uint8_t* at(uint32_t rva) { return reinterpret_cast<const uint8_t*>(g_mod.base + rva); }
bool in_img(uint64_t rva, size_t len) { return rva <= g_mod.size && len <= g_mod.size - rva; }
bool in_sec(uint32_t rva, const Section& s) { return rva >= s.lo && rva < s.hi; }
int32_t i32(uint32_t rva) { int32_t v; std::memcpy(&v, at(rva), 4); return v; }
uint64_t u64(uint32_t rva) { uint64_t v; std::memcpy(&v, at(rva), 8); return v; }
uintptr_t abs_of(uint32_t rva) { return g_mod.base + rva; }

uint32_t rva_in(uintptr_t a) {
    return a >= g_mod.base && a - g_mod.base < g_mod.size ? static_cast<uint32_t>(a - g_mod.base) : 0;
}

// rip-relative / rel32 target: the disp32 at rva + k, the instruction ending e bytes after it.
bool rel_target(int64_t disp_at, int64_t e, uint32_t& out) {
    if (disp_at < 0 || !in_img(static_cast<uint64_t>(disp_at), 4)) return false;
    int64_t v = disp_at + 4 + e + i32(static_cast<uint32_t>(disp_at));
    if (v < 0 || v >= g_mod.size) return false;
    out = static_cast<uint32_t>(v);
    return true;
}

// The RVA a stored pointer points at.
bool ptr_at(uint32_t rva, uint32_t& out) {
    if (!in_img(rva, 8)) return false;
    uint64_t q = u64(rva);
    if (q < g_mod.base || q - g_mod.base >= g_mod.size) return false;
    out = static_cast<uint32_t>(q - g_mod.base);
    return true;
}

bool match(uint32_t rva, const Pattern& p, size_t from = 0) {
    if (!p.ok || !in_img(rva, p.size())) return false;
    const uint8_t* m = at(rva);
    for (size_t i = from; i < p.size(); ++i)
        if ((m[i] & p.mask[i]) != p.val[i]) return false;
    return true;
}

// ---- .pdata ---------------------------------------------------------------------------------

const RUNTIME_FUNCTION* rf_at(uint32_t rva) {
    const Module& m = g_mod;
    size_t lo = 0, hi = m.pdata_n;
    while (lo < hi) {
        size_t mid = (lo + hi) / 2;
        if (m.pdata[mid].BeginAddress <= rva) lo = mid + 1; else hi = mid;
    }
    if (!lo) return nullptr;
    const RUNTIME_FUNCTION* f = &m.pdata[lo - 1];
    return rva < f->EndAddress ? f : nullptr;
}

const RUNTIME_FUNCTION* chain_parent(const RUNTIME_FUNCTION* f) {
    uint32_t u = f->UnwindData;
    if (!in_img(u, 4)) return nullptr;
    const uint8_t* ui = at(u);
    if (!((ui[0] >> 3) & UNW_FLAG_CHAININFO)) return nullptr;
    uint32_t off = u + 4 + ((ui[2] + 1u) & ~1u) * 2;
    if (!in_img(off, sizeof(RUNTIME_FUNCTION))) return nullptr;
    auto c = reinterpret_cast<const RUNTIME_FUNCTION*>(at(off));
    return rf_at(c->BeginAddress);
}

// The primary function holding rva (chained fragments folded into their parent).
const RUNTIME_FUNCTION* root_of(uint32_t rva) {
    const RUNTIME_FUNCTION* f = rf_at(rva);
    for (int i = 0; f && i < 8; ++i) {
        const RUNTIME_FUNCTION* p = chain_parent(f);
        if (!p) return f;
        f = p;
    }
    return f;
}

void build_frags() {
    Module& m = g_mod;
    if (m.frags_ready) return;
    for (size_t i = 0; i < m.pdata_n; ++i) {
        if (!chain_parent(&m.pdata[i])) continue;
        if (const RUNTIME_FUNCTION* r = root_of(m.pdata[i].BeginAddress))
            m.frags.emplace_back(r->BeginAddress, static_cast<uint32_t>(i));
    }
    std::sort(m.frags.begin(), m.frags.end());
    m.frags_ready = true;
}

// The ranges of the function whose primary entry begins at root (split fragments included).
void fragments(uint32_t root, std::vector<Section>& out) {
    out.clear();
    const RUNTIME_FUNCTION* r = rf_at(root);
    if (!r || r->BeginAddress != root) return;
    out.push_back({r->BeginAddress, r->EndAddress});
    build_frags();
    auto it = std::lower_bound(g_mod.frags.begin(), g_mod.frags.end(), std::make_pair(root, 0u));
    for (; it != g_mod.frags.end() && it->first == root; ++it) {
        const RUNTIME_FUNCTION& f = g_mod.pdata[it->second];
        out.push_back({f.BeginAddress, f.EndAddress});
    }
}

// The function holding rva, as ranges; a leaf function with no unwind data gets 0x200 bytes.
void function_ranges(uint32_t rva, std::vector<Section>& out) {
    if (const RUNTIME_FUNCTION* r = root_of(rva)) fragments(r->BeginAddress, out);
    else out.assign(1, Section{rva, std::min(rva + 0x200u, g_mod.text.hi)});
}

bool is_function_start(uint32_t rva) {
    if (!in_sec(rva, g_mod.text)) return false;
    if (const RUNTIME_FUNCTION* f = rf_at(rva)) return f->BeginAddress == rva && !chain_parent(f);
    // a leaf function without unwind data follows padding, a return, or the exact end of the
    // previous function's unwind range (one that ends in a tail jump)
    if (rva <= g_mod.text.lo) return false;
    if (at(rva - 1)[0] == 0xCC || at(rva - 1)[0] == 0xC3) return true;
    const RUNTIME_FUNCTION* p = rf_at(rva - 1);
    return p && p->EndAddress == rva;
}

// Length of a detour jump at rva, or 0.
size_t hook_len(uint32_t rva) {
    if (!in_img(rva, 16)) return 0;
    const uint8_t* c = at(rva);
    if (c[0] == 0xE9) return 5;
    if (c[0] == 0xEB) return 2;
    if (c[0] == 0xFF && c[1] == 0x25) return 6;
    if (c[0] == 0x48 && c[1] == 0xB8 && c[10] == 0xFF && c[11] == 0xE0) return 12;
    if (c[0] == 0x49 && c[1] == 0xBB && c[10] == 0x41 && c[11] == 0xFF && c[12] == 0xE3) return 13;
    if (c[0] == 0x68 && c[5] == 0xC3) return 6;
    return 0;
}

// Direct calls in a function: E8 rel32 to the start of a function, left to right.
void call_sites(uint32_t rva, std::vector<uint32_t>& out) {
    std::vector<Section> fr;
    function_ranges(rva, fr);
    for (const Section& s : fr) {
        for (uint32_t i = s.lo; i + 5 <= s.hi; ++i) {
            uint32_t t;
            if (at(i)[0] != 0xE8 || !rel_target(i + 1, 0, t) || !is_function_start(t)) continue;
            out.push_back(i);
            i += 4;
        }
    }
}

uint32_t call_target(uint32_t site) {
    uint32_t t = 0;
    rel_target(site + 1, 0, t);
    return t;
}

// ---- tables in .rdata -----------------------------------------------------------------------

bool ident_string(uint32_t rva, const char* want = nullptr) {
    if (!in_sec(rva, g_mod.rdata)) return false;
    const char* s = reinterpret_cast<const char*>(at(rva));
    size_t n = 0;
    for (; n < 200 && rva + n < g_mod.rdata.hi; ++n) {
        char c = s[n];
        if (!c) break;
        if (!((c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_'))
            return false;
    }
    if (!n || n == 200 || rva + n >= g_mod.rdata.hi || s[n]) return false;
    return !want || std::strcmp(s, want) == 0;
}

// A {name, fn} (name_first) or {fn, name} pair at rva.
bool pair_at(uint32_t rva, bool name_first, uint32_t* name_out = nullptr, uint32_t* fn_out = nullptr) {
    uint32_t a, b;
    if (!ptr_at(rva, a) || !ptr_at(rva + 8, b)) return false;
    uint32_t name = name_first ? a : b, fn = name_first ? b : a;
    if (!in_sec(fn, g_mod.text) || !ident_string(name)) return false;
    if (name_out) *name_out = name;
    if (fn_out) *fn_out = fn;
    return true;
}

// A {Z_Construct_UFunction, name} link entry: the constructor loads FFunctionParams (lea rdx)
// whose NameUTF8 (+0x10) is the same name.
bool link_pair_at(uint32_t rva) {
    uint32_t name, fn;
    if (!pair_at(rva, false, &name, &fn)) return false;
    for (uint32_t k = fn; k < fn + 0x30 && in_img(k, 7); ++k) {
        const uint8_t* c = at(k);
        uint32_t params, pname;
        if (c[0] == 0x48 && c[1] == 0x8D && c[2] == 0x15 && rel_target(k + 3, 0, params) &&
            ptr_at(params + 0x10, pname))
            return pname == name;
    }
    return false;
}

// A {name, exec} natives pair (and not the middle of a link info run read one slot late).
bool native_pair_at(uint32_t rva) { return pair_at(rva, true) && !(rva >= 8 && link_pair_at(rva - 8)); }

// ---------------------------------------------------------------------------------------------
// Rules (docs/RULES.md)

struct Step {
    char op = 0;
    char sub = 0;          // K: 'n' or 'f'; T: 't', 'r' or 'd'
    std::string text;      // S/W/E/=/X/K argument
    Pattern pat;           // P/I/J/?/! pattern; S/W bytes
    int64_t a = 0, b = 0;  // numbers
    int size = 0;          // V: value size
    int64_t via = -1;      // V@k: read through the rel32 at +k
    int dep = -1;          // E/=/X/Z: entry index
};

struct Prog {
    std::vector<Step> steps;
    size_t pc = 0;
    std::vector<uint32_t> c;
    bool done = false;
    Status status = Status::NotFound;
    const char* detail = "";
};

const char* empty_detail(char op) {
    switch (op) {
    case 'S': case 'W': return "rule: the string is not in .rdata";
    case 'P': return "rule: the pattern matches nothing in .text";
    case 'E': return "rule: the entry it starts from did not resolve";
    case 'R': return "rule: no code reads the address";
    case 'Q': return "rule: no table points at the address";
    case 'F': return "rule: the address is not in a known function";
    case 'I': case 'J': return "rule: the pattern is not in the function";
    case '@': return "rule: the reference points outside the image";
    case '*': return "rule: the stored pointer points outside the image";
    case '?': case '!': return "rule: the bytes there are not the expected ones";
    case 'T': return "rule: the address is in another section";
    case 'K': return "rule: the name is not in the table";
    case 'N': return "rule: no natives table there";
    case '=': return "rule: does not agree with the entry it is checked against";
    case 'C': return "rule: the function makes no direct calls";
    case 'Y': return "rule: the table holds no code pointers there";
    case 'X': return "rule: no candidate calls the entry";
    case 'Z': return "rule: no call site calls the entry";
    case 'V': return "rule: a value there is not the expected one";
    case '+': return "rule: the offset leaves the image";
    }
    return "rule: no candidate left";
}

int entry_index(const char* name) {
    for (size_t i = 0; i < kEntryCount; ++i)
        if (std::strcmp(name, kEntries[i].name) == 0) return static_cast<int>(i);
    return -1;
}

bool parse_num(const char*& s, const char* end, int64_t& out) {
    bool neg = false;
    if (s < end && *s == '-') { neg = true; ++s; }
    int64_t v = 0;
    const char* st = s;
    while (s < end && hexval(*s) >= 0 && v < (int64_t(1) << 40)) v = v * 16 + hexval(*s++);
    if (s == st) return false;
    out = neg ? -v : v;
    return true;
}

bool parse_rule(const char* rule, Prog& p) {
    p = Prog();
    if (!rule || !*rule) return false;
    const char* s = rule;
    while (*s) {
        const char* e = std::strchr(s, '|');
        if (!e) e = s + std::strlen(s);
        Step st;
        st.op = *s;
        const char* a = s + 1;
        switch (st.op) {
        case 'S': case 'W': {
            st.text.assign(a, e);
            if (st.text.size() < 2) return false;
            Pattern& pt = st.pat;
            for (char ch : st.text) {
                pt.val.push_back(static_cast<uint8_t>(ch)); pt.mask.push_back(0xFF);
                if (st.op == 'W') { pt.val.push_back(0); pt.mask.push_back(0xFF); }
            }
            for (int z = st.op == 'W' ? 2 : 1; z > 0; --z) { pt.val.push_back(0); pt.mask.push_back(0xFF); }
            pt.ok = true;
            break;
        }
        case 'P': case 'I': case 'J': case '?': case '!':
            st.pat = parse_pattern(a, e);
            if (!st.pat.ok || ((st.op == 'P') && !has_anchor(st.pat))) return false;
            break;
        case 'E': case '=': case 'X': case 'Z':
            st.text.assign(a, e);
            st.dep = entry_index(st.text.c_str());
            if (st.dep < 0) return false;
            break;
        case 'K':
            if (a >= e || (*a != 'n' && *a != 'f')) return false;
            st.sub = *a;
            st.text.assign(a + 1, e);
            if (st.text.empty()) return false;
            break;
        case 'R':
            if (a < e && !parse_num(a, e, st.a)) return false;
            if (st.a < 0 || st.a > 1 || a != e) return false;
            break;
        case '+': case '-':
            if (!parse_num(a, e, st.a) || a != e) return false;
            if (st.op == '-') st.a = -st.a;
            st.op = '+';
            break;
        case '@':
            if (!parse_num(a, e, st.a)) return false;
            if (a < e && *a == ',') { ++a; if (!parse_num(a, e, st.b)) return false; }
            if (a != e) return false;
            break;
        case 'Y':
            if (!parse_num(a, e, st.a) || a >= e || *a != ',') return false;
            ++a;
            if (!parse_num(a, e, st.b) || a != e || st.a < 0 || st.b <= st.a || st.b - st.a > 4096) return false;
            break;
        case 'V': {  // V<off>=<val>[/<size>], or V@<k>+<off>=... through the rel32 at +k
            if (a < e && *a == '@') {
                ++a;
                if (!parse_num(a, e, st.via) || st.via < 0 || a >= e || *a != '+') return false;
                ++a;
            }
            if (!parse_num(a, e, st.a) || a >= e || *a != '=') return false;
            ++a;
            int64_t sz = 4;
            if (!parse_num(a, e, st.b)) return false;
            if (a < e && *a == '/') { ++a; if (!parse_num(a, e, sz)) return false; }
            if (a != e || (sz != 1 && sz != 2 && sz != 4 && sz != 8)) return false;
            st.size = static_cast<int>(sz);
            break;
        }
        case 'T':
            if (e - a != 1 || (*a != 't' && *a != 'r' && *a != 'd')) return false;
            st.sub = *a;
            break;
        case 'Q': case 'F': case '*': case 'N': case '1': case 'L': case 'C':
            if (a != e) return false;
            break;
        default:
            return false;
        }
        if ((st.op == 'S' || st.op == 'W' || st.op == 'P' || st.op == 'E') != p.steps.empty()) return false;
        p.steps.push_back(std::move(st));
        s = *e ? e + 1 : e;
    }
    return !p.steps.empty();
}

bool is_barrier(char op) { return op == 'S' || op == 'W' || op == 'P' || op == 'R' || op == 'Q'; }

void finish(Prog& p, Status s, const char* why) {
    p.done = true;
    p.status = s;
    p.detail = why;
}

void dedupe(std::vector<uint32_t>& v) {
    std::sort(v.begin(), v.end());
    v.erase(std::unique(v.begin(), v.end()), v.end());
}

// One step that needs no pass over the image.
void apply(Prog& p, const Step& st, const uintptr_t* res_addr) {
    std::vector<uint32_t> out;
    std::vector<Section> fr;
    std::vector<uint32_t> calls;
    const uint32_t dep_rva = st.dep >= 0 && (st.op == 'E' || st.op == '=' || st.op == 'X' || st.op == 'Z') ? rva_in(res_addr[st.dep]) : 0;
    switch (st.op) {
    case 'E':
        if (dep_rva) out.push_back(dep_rva);
        break;
    case '=':
        for (uint32_t c : p.c)
            if (c == dep_rva) out.push_back(c);
        break;
    case 'Z':
        for (uint32_t c : p.c)
            if (at(c)[0] == 0xE8 && call_target(c) == dep_rva) out.push_back(c);
        break;
    case 'X':
        for (uint32_t c : p.c) {
            calls.clear();
            call_sites(c, calls);
            for (uint32_t s : calls)
                if (call_target(s) == dep_rva) { out.push_back(c); break; }
        }
        break;
    case 'F':
        for (uint32_t c : p.c)
            if (const RUNTIME_FUNCTION* r = root_of(c)) out.push_back(r->BeginAddress);
        break;
    case 'I':
        for (uint32_t c : p.c) {
            const RUNTIME_FUNCTION* f = rf_at(c);
            uint32_t end = f ? f->EndAddress : std::min(c + 0x200u, g_mod.text.hi);
            for (uint32_t i = c; i + st.pat.size() <= end; ++i)
                if (match(i, st.pat)) { out.push_back(i); break; }
        }
        break;
    case 'J':
        for (uint32_t c : p.c) {
            function_ranges(c, fr);
            for (const Section& s : fr)
                for (uint32_t i = s.lo; i + st.pat.size() <= s.hi; ++i)
                    if (match(i, st.pat)) out.push_back(i);
        }
        break;
    case '+':
        for (uint32_t c : p.c) {
            int64_t v = static_cast<int64_t>(c) + st.a;
            if (v >= 0 && v < g_mod.size) out.push_back(static_cast<uint32_t>(v));
        }
        break;
    case '@':
        for (uint32_t c : p.c) {
            uint32_t t;
            if (rel_target(static_cast<int64_t>(c) + st.a, st.b, t)) out.push_back(t);
        }
        break;
    case '*':
        for (uint32_t c : p.c) {
            uint32_t t;
            if (ptr_at(c, t)) out.push_back(t);
        }
        break;
    case '?': case '!':
        for (uint32_t c : p.c)
            if (match(c, st.pat) == (st.op == '?')) out.push_back(c);
        break;
    case 'T': {
        const Section& s = st.sub == 't' ? g_mod.text : st.sub == 'r' ? g_mod.rdata : g_mod.data;
        for (uint32_t c : p.c)
            if (in_sec(c, s)) out.push_back(c);
        break;
    }
    case 'K':
        for (uint32_t c : p.c) {
            const bool nf = st.sub == 'n';
            for (uint32_t i = 0; i < 4096; ++i) {
                uint32_t e = c + 16 * i, name;
                if (!pair_at(e, nf, &name)) break;
                if (ident_string(name, st.text.c_str())) { out.push_back(e); break; }
            }
        }
        break;
    case 'N':
        for (uint32_t c : p.c)
            if (native_pair_at(c) && !(c >= 16 && native_pair_at(c - 16))) out.push_back(c);
        break;
    case '1':
        if (!p.c.empty()) out.push_back(p.c.front());
        break;
    case 'L':
        if (!p.c.empty()) out.push_back(p.c.back());
        break;
    case 'C':
        for (uint32_t c : p.c) call_sites(c, out);
        break;
    case 'Y':
        for (uint32_t c : p.c)
            for (int64_t i = st.a; i < st.b; ++i) {
                uint32_t t;
                if (ptr_at(static_cast<uint32_t>(c + 8 * i), t) && in_sec(t, g_mod.text)) out.push_back(t);
            }
        break;
    case 'V':
        for (uint32_t c : p.c) {
            uint32_t from = c;
            if (st.via >= 0 && !rel_target(c + static_cast<uint32_t>(st.via), 0, from)) continue;
            int64_t a = static_cast<int64_t>(from) + st.a;
            if (a < 0 || !in_img(static_cast<uint64_t>(a), 8)) continue;
            uint64_t v = 0;
            std::memcpy(&v, at(static_cast<uint32_t>(a)), static_cast<size_t>(st.size));
            if (v == static_cast<uint64_t>(st.b)) out.push_back(c);
        }
        break;
    }
    dedupe(out);
    p.c.swap(out);
}

// ---- passes over the image ------------------------------------------------------------------

struct ScanReq {
    const Pattern* pat;
    std::vector<uint32_t>* out;
    char kind;  // 'P', 'S', 'W'
    size_t anchor;
    uint32_t callee = 0;
};

bool common_byte(uint8_t b) {
    return b == 0x00 || b == 0x48 || b == 0x8B || b == 0x89 || b == 0xFF || b == 0xCC || b == 0x24 ||
           b == 0x8D || b == 0x4C || b == 0x44 || b == 0x0F || b == 0x85 || b == 0xC0 || b == 0x01;
}

// Every pattern over one section in a single pass. Each pattern is keyed on a window of up to
// four of its bytes (the rarest-looking known ones); the window goes in one of 8 buckets. An
// SSSE3 prefilter looks at 16 positions at a time: a position survives for a bucket when every
// byte of the window agrees with that bucket in both nibbles (a superset of the windows), and
// then only that bucket's patterns are compared.
// Many patterns (a batch of candidate rules): every position's two bytes looked up in a bitmap of
// the patterns' rarest known pairs, then a sorted key list. Scales with the number of patterns.
void multi_scan_many(const Section& sec, std::vector<ScanReq>& reqs) {
    std::vector<uint64_t> bits(65536 / 64, 0);
    std::vector<std::pair<uint16_t, uint32_t>> keys;
    for (size_t r = 0; r < reqs.size(); ++r) {
        const Pattern& p = *reqs[r].pat;
        size_t best = SIZE_MAX;
        int best_score = -1;
        for (size_t j = 0; j + 1 < p.size(); ++j) {
            if (p.mask[j] != 0xFF || p.mask[j + 1] != 0xFF) continue;
            int score = (common_byte(p.val[j]) ? 0 : 1) + (common_byte(p.val[j + 1]) ? 0 : 1);
            if (score > best_score) { best_score = score; best = j; }
            if (score == 2) break;
        }
        if (best == SIZE_MAX) continue;
        reqs[r].anchor = best;
        uint16_t k = static_cast<uint16_t>(p.val[best] | (p.val[best + 1] << 8));
        bits[k >> 6] |= 1ull << (k & 63);
        keys.emplace_back(k, static_cast<uint32_t>(r));
    }
    std::sort(keys.begin(), keys.end());
    const uint8_t* mem = at(0);
    for (uint32_t i = sec.lo; i + 1 < sec.hi; ++i) {
        uint16_t k = static_cast<uint16_t>(mem[i] | (mem[i + 1] << 8));
        if (!(bits[k >> 6] & (1ull << (k & 63)))) continue;
        auto it = std::lower_bound(keys.begin(), keys.end(), std::make_pair(k, 0u));
        for (; it != keys.end() && it->first == k; ++it) {
            ScanReq& q = reqs[it->second];
            if (i < sec.lo + q.anchor) continue;
            uint32_t s = i - static_cast<uint32_t>(q.anchor);
            if (s + q.pat->size() > sec.hi || !match(s, *q.pat)) continue;
            if (q.kind == 'W' && (s & 1)) continue;
            if (q.callee && (s + 5 > sec.hi || mem[s] != 0xE8 || call_target(s) != q.callee)) continue;
            if (q.out->size() < 100000) q.out->push_back(s);
        }
    }
}

void multi_scan(const Section& sec, std::vector<ScanReq>& reqs) {
    if (reqs.empty() || sec.hi <= sec.lo + 1) return;
    // the bucketed prefilter below pays off for a map's worth of patterns, not for thousands
    if (reqs.size() > 64) { multi_scan_many(sec, reqs); return; }
    constexpr int K = 4;
    alignas(16) uint8_t lo[K][16] = {}, hi[K][16] = {};
    std::vector<uint32_t> bucket[8];
    std::vector<std::string> windows;
    for (size_t r = 0; r < reqs.size(); ++r) {
        const Pattern& p = *reqs[r].pat;
        size_t best = SIZE_MAX;
        int best_score = -1;
        for (size_t j = 0; j < p.size(); ++j) {
            int score = 0, known = 0;
            for (size_t k = 0; k < K && j + k < p.size(); ++k) {
                if (p.mask[j + k] != 0xFF) continue;
                ++known;
                score += common_byte(p.val[j + k]) ? 1 : 3;
            }
            if (known >= 2 && score > best_score) { best_score = score; best = j; }
        }
        if (best == SIZE_MAX) continue;
        reqs[r].anchor = best;
        std::string key;
        for (size_t k = 0; k < K; ++k) {
            const size_t q = best + k;
            key += static_cast<char>(q < p.size() ? p.mask[q] : 0);
            key += static_cast<char>(q < p.size() ? (p.val[q] & p.mask[q]) : 0);
        }
        size_t w = 0;
        while (w < windows.size() && windows[w] != key) ++w;
        if (w == windows.size()) windows.push_back(key);
        const int b = static_cast<int>(w & 7);
        bucket[b].push_back(static_cast<uint32_t>(r));
        const uint8_t bit = static_cast<uint8_t>(1u << b);
        for (size_t k = 0; k < K; ++k) {
            const uint8_t m = static_cast<uint8_t>(key[2 * k]), v = static_cast<uint8_t>(key[2 * k + 1]);
            for (int x = 0; x < 256; ++x)
                if ((x & m) == v) { lo[k][x & 15] |= bit; hi[k][x >> 4] |= bit; }
        }
    }
    const uint8_t* mem = at(0);
#ifdef REBIRTH_ADDR_PROFILE
    size_t n_pre = 0, n_match = 0;
#define PROFILE_COUNT(x) ++(x)
#else
#define PROFILE_COUNT(x)
#endif
    auto check = [&](uint32_t i, unsigned buckets) {
        PROFILE_COUNT(n_pre);
        for (int b = 0; b < 8; ++b) {
            if (!((buckets >> b) & 1)) continue;
            for (uint32_t r : bucket[b]) {
                PROFILE_COUNT(n_match);
                ScanReq& q = reqs[r];
                if (i < sec.lo + q.anchor) continue;
                uint32_t s = i - static_cast<uint32_t>(q.anchor);
                if (s + q.pat->size() > sec.hi || !match(s, *q.pat)) continue;
                if (q.kind == 'W' && (s & 1)) continue;
                if (q.callee && (s + 5 > sec.hi || mem[s] != 0xE8 || call_target(s) != q.callee)) continue;
                if (q.out->size() < 100000) q.out->push_back(s);
            }
        }
    };
    __m128i L[K], H[K];
    for (int k = 0; k < K; ++k) {
        L[k] = _mm_load_si128(reinterpret_cast<const __m128i*>(lo[k]));
        H[k] = _mm_load_si128(reinterpret_cast<const __m128i*>(hi[k]));
    }
    const __m128i nib = _mm_set1_epi8(0x0F), zero = _mm_setzero_si128();
    alignas(16) uint8_t lanes[16];
    uint32_t i = sec.lo;
    for (; i + 16 + K - 1 <= sec.hi; i += 16) {
        __m128i acc = _mm_set1_epi8(-1);
        for (int k = 0; k < K; ++k) {
            const __m128i v = _mm_loadu_si128(reinterpret_cast<const __m128i*>(mem + i + k));
            acc = _mm_and_si128(acc, _mm_and_si128(_mm_shuffle_epi8(L[k], _mm_and_si128(v, nib)),
                                                   _mm_shuffle_epi8(H[k], _mm_and_si128(_mm_srli_epi16(v, 4), nib))));
        }
        unsigned m = ~static_cast<unsigned>(_mm_movemask_epi8(_mm_cmpeq_epi8(acc, zero))) & 0xFFFFu;
        if (!m) continue;
        _mm_store_si128(reinterpret_cast<__m128i*>(lanes), acc);
        while (m) {
            unsigned long bit;
            _BitScanForward(&bit, m);
            m &= m - 1;
            check(i + bit, lanes[bit]);
        }
    }
    for (; i < sec.hi; ++i) {
        unsigned b = 0xFF;
        for (int k = 0; k < K && i + k < sec.hi; ++k) b &= lo[k][mem[i + k] & 15] & hi[k][mem[i + k] >> 4];
        if (b) check(i, b);
    }
#ifdef REBIRTH_ADDR_PROFILE
    std::fprintf(stderr, "  scan %u KB, %zu patterns in %zu windows: %zu past the prefilter, %zu compared\n",
                 (sec.hi - sec.lo) >> 10, reqs.size(), windows.size(), n_pre, n_match);
#endif
#undef PROFILE_COUNT
}

struct RefReq {
    uint32_t target;
    int extra;
    std::vector<uint32_t>* out;
};

// Code that reads any of the targets rip-relative (ModRM rip operand, or E8/E9 rel32).
void ref_scan(std::vector<RefReq>& reqs) {
    if (reqs.empty()) return;
    std::sort(reqs.begin(), reqs.end(), [](const RefReq& a, const RefReq& b) { return a.target < b.target; });
    std::vector<uint32_t> t0, t1;
    for (const RefReq& r : reqs) (r.extra ? t1 : t0).push_back(r.target);
    const uint8_t* mem = at(0);
    const Section& s = g_mod.text;
    auto hit = [&](uint32_t pos, uint32_t target, int extra) {
        auto it = std::lower_bound(reqs.begin(), reqs.end(), target,
                                   [](const RefReq& a, uint32_t t) { return a.target < t; });
        for (; it != reqs.end() && it->target == target; ++it)
            if (it->extra == extra && it->out->size() < 100000) it->out->push_back(pos);
    };
    // a hashed bitmap of the targets (2^20 bits) turns away almost every reference before the
    // binary search
    std::vector<uint64_t> filt(1u << 14, 0);
    auto slot = [](uint32_t t) { return (t * 0x9E3779B1u) >> 12; };
    for (const RefReq& r : reqs) {
        const uint32_t h = slot(r.target);
        filt[h >> 6] |= 1ull << (h & 63);
    }
    auto maybe = [&](uint32_t t) {
        const uint32_t h = slot(t);
        return (filt[h >> 6] >> (h & 63)) & 1;
    };
    auto check = [&](uint32_t p) {  // p: the displacement, after the opcode or ModRM byte
        const uint8_t b = mem[p - 1];
        const bool modrm = (b & 0xC7) == 0x05;
        int32_t d;
        std::memcpy(&d, mem + p, 4);
        const int64_t t = static_cast<int64_t>(p) + 4 + d;
        if (t < 0 || t + 1 >= g_mod.size) return;
        if (!t0.empty() && maybe(static_cast<uint32_t>(t)) &&
            std::binary_search(t0.begin(), t0.end(), static_cast<uint32_t>(t)))
            hit(p, static_cast<uint32_t>(t), 0);
        if (modrm && !t1.empty() && maybe(static_cast<uint32_t>(t + 1)) &&
            std::binary_search(t1.begin(), t1.end(), static_cast<uint32_t>(t + 1)))
            hit(p, static_cast<uint32_t>(t + 1), 1);
    };
    // 16 bytes at a time: a ModRM with a rip operand ((b & C7) == 05), or E8/E9 when a target is
    // code (a call or jump never lands in data; 05 stands in, already a ModRM match)
    bool code = false;
    for (const RefReq& r : reqs) code = code || in_sec(r.target, s);
    const __m128i kC7 = _mm_set1_epi8(static_cast<char>(0xC7)), k05 = _mm_set1_epi8(0x05);
    const __m128i kE8 = code ? _mm_set1_epi8(static_cast<char>(0xE8)) : k05;
    const __m128i kE9 = code ? _mm_set1_epi8(static_cast<char>(0xE9)) : k05;
    uint32_t o = s.lo;  // the byte before the displacement
    for (; o + 16 + 4 <= s.hi; o += 16) {
        const __m128i v = _mm_loadu_si128(reinterpret_cast<const __m128i*>(mem + o));
        const __m128i hitv = _mm_or_si128(_mm_cmpeq_epi8(_mm_and_si128(v, kC7), k05),
                                          _mm_or_si128(_mm_cmpeq_epi8(v, kE8), _mm_cmpeq_epi8(v, kE9)));
        unsigned m = static_cast<unsigned>(_mm_movemask_epi8(hitv));
        while (m) {
            unsigned long bit;
            _BitScanForward(&bit, m);
            m &= m - 1;
            check(o + bit + 1);
        }
    }
    for (uint32_t p = o + 1; p + 4 <= s.hi; ++p) {
        const uint8_t b = mem[p - 1];
        if ((b & 0xC7) == 0x05 || b == 0xE8 || b == 0xE9) check(p);
    }
}

// 8-aligned pointers in .rdata to any of the targets.
void qword_scan(std::vector<RefReq>& reqs) {
    if (reqs.empty()) return;
    std::sort(reqs.begin(), reqs.end(), [](const RefReq& a, const RefReq& b) { return a.target < b.target; });
    std::vector<uint32_t> ts;
    for (const RefReq& r : reqs) ts.push_back(r.target);
    const Section& s = g_mod.rdata;
    for (uint32_t p = (s.lo + 7) & ~7u; p + 8 <= s.hi; p += 8) {
        uint64_t q = u64(p);
        if (q < g_mod.base || q - g_mod.base >= g_mod.size) continue;
        const uint32_t t = static_cast<uint32_t>(q - g_mod.base);
        if (!std::binary_search(ts.begin(), ts.end(), t)) continue;
        for (auto it = std::lower_bound(reqs.begin(), reqs.end(), t,
                                        [](const RefReq& a, uint32_t v) { return a.target < v; });
             it != reqs.end() && it->target == t; ++it)
            if (it->out->size() < 100000) it->out->push_back(p);
    }
}

#ifdef REBIRTH_ADDR_PROFILE
// Thread CPU time in ms (unaffected by other processes competing for the CPU).
double cpu_ms() {
    FILETIME c, e, k, u;
    GetThreadTimes(GetCurrentThread(), &c, &e, &k, &u);
    return (static_cast<double>((static_cast<uint64_t>(k.dwHighDateTime) << 32) | k.dwLowDateTime) +
            static_cast<double>((static_cast<uint64_t>(u.dwHighDateTime) << 32) | u.dwLowDateTime)) / 1e4;
}
#define PROFILE_MARK(t) const double t = cpu_ms()
#define PROFILE_SAY(...) std::fprintf(stderr, __VA_ARGS__)
#else
#define PROFILE_MARK(t)
#define PROFILE_SAY(...)
#endif

// Run programs together: each pass over the image serves every program waiting for one.
// Entry references (E, =, X) read res_addr/res_status; when progs are the map's entries
// themselves, progs[i] fills slot i as it finishes and others wait for it.
void execute(std::vector<Prog>& progs, uintptr_t* res_addr, Status* res_status, bool progs_are_entries) {
    auto publish = [&](size_t i) {
        if (!progs_are_entries) return;
        const Prog& p = progs[i];
        res_status[i] = p.status;
        res_addr[i] = p.status == Status::Ok ? abs_of(p.c.front()) : 0;
    };
    for (int round = 0; round < 64; ++round) {
        PROFILE_MARK(t_steps);
        bool moved = true;
        while (moved) {
            moved = false;
            for (size_t i = 0; i < progs.size(); ++i) {
                Prog& p = progs[i];
                while (!p.done) {
                    if (p.pc == p.steps.size()) {
                        if (p.c.size() == 1) finish(p, Status::Ok, "found by its rule");
                        else finish(p, Status::Ambiguous, "rule: more than one candidate left");
                        publish(i);
                        moved = true;
                        break;
                    }
                    const Step& st = p.steps[p.pc];
                    if (is_barrier(st.op)) break;
                    if (st.op == 'E' || st.op == '=' || st.op == 'X' || st.op == 'Z') {
                        const size_t d = static_cast<size_t>(st.dep);
                        if (progs_are_entries && !progs[d].done) break;
                        if (res_status[d] != Status::Ok) {
                            finish(p, Status::NotFound, "rule: an entry it depends on did not resolve");
                            publish(i);
                            moved = true;
                            break;
                        }
                    }
                    apply(p, st, res_addr);
                    ++p.pc;
                    moved = true;
                    if (p.c.empty()) {
                        finish(p, Status::NotFound, empty_detail(st.op));
                        publish(i);
                    }
                }
            }
        }
        std::vector<ScanReq> text_scan, rdata_scan;
        std::vector<RefReq> refs, qwords;
        std::vector<std::vector<uint32_t>> outs(progs.size());
        std::vector<size_t> waiting;
        for (size_t i = 0; i < progs.size(); ++i) {
            Prog& p = progs[i];
            if (p.done || p.pc >= p.steps.size() || !is_barrier(p.steps[p.pc].op)) continue;
            const Step& st = p.steps[p.pc];
            waiting.push_back(i);
            switch (st.op) {
            case 'P': text_scan.push_back({&st.pat, &outs[i], 'P', 0}); break;
            case 'S': case 'W': rdata_scan.push_back({&st.pat, &outs[i], st.op, 0}); break;
            case 'R': for (uint32_t c : p.c) refs.push_back({c, static_cast<int>(st.a), &outs[i]}); break;
            case 'Q': for (uint32_t c : p.c) qwords.push_back({c, 0, &outs[i]}); break;
            }
        }
        if (waiting.empty()) break;
        PROFILE_MARK(t0);
        multi_scan(g_mod.text, text_scan);
        PROFILE_MARK(t1);
        multi_scan(g_mod.rdata, rdata_scan);
        PROFILE_MARK(t2);
        ref_scan(refs);
        PROFILE_MARK(t3);
        qword_scan(qwords);
        PROFILE_MARK(t4);
        PROFILE_SAY("round %d: steps %.0f ms; text %zu pat %.0f ms; rdata %zu pat %.0f ms; refs %zu %.0f ms; qwords %zu %.0f ms\n",
                    round, t0 - t_steps, text_scan.size(), t1 - t0, rdata_scan.size(), t2 - t1, refs.size(), t3 - t2,
                    qwords.size(), t4 - t3);
        for (size_t i : waiting) {
            Prog& p = progs[i];
            dedupe(outs[i]);
            p.c.swap(outs[i]);
            const char op = p.steps[p.pc].op;
            ++p.pc;
            if (p.c.empty()) {
                finish(p, Status::NotFound, empty_detail(op));
                publish(i);
            }
        }
    }
    for (size_t i = 0; i < progs.size(); ++i)
        if (!progs[i].done) {
            finish(progs[i], Status::NotFound, "rule: depends on an entry that did not finish");
            publish(i);
        }
}

// What every entry of a kind must be, whatever its rule.
Status kind_check(Kind k, uint32_t rva, const char*& why) {
    switch (k) {
    case Kind::Function:
        if (!is_function_start(rva)) { why = "not the start of a function"; return Status::CheckFailed; }
        break;
    case Kind::Code:
        if (!in_sec(rva, g_mod.text)) { why = "not in .text"; return Status::CheckFailed; }
        break;
    case Kind::Global:
        if (!in_sec(rva, g_mod.data)) { why = "not in .data"; return Status::CheckFailed; }
        break;
    case Kind::Table: {
        uint32_t t;
        if (!in_sec(rva, g_mod.rdata)) { why = "not in .rdata"; return Status::CheckFailed; }
        if (!ptr_at(rva, t) || (!in_sec(t, g_mod.text) && !in_sec(t, g_mod.rdata))) {
            why = "its first pointer is not into code or constant data";
            return Status::CheckFailed;
        }
        break;
    }
    }
    return Status::Ok;
}

void ensure_resolved() {
    mod();
    AcquireSRWLockExclusive(&g_lock);
    if (!g_cache.done) {
        LARGE_INTEGER f, t0, t1;
        QueryPerformanceFrequency(&f);
        QueryPerformanceCounter(&t0);
        std::vector<Prog> progs(kEntryCount);
        for (size_t i = 0; i < kEntryCount; ++i)
            if (!parse_rule(kEntries[i].rule, progs[i])) finish(progs[i], Status::BadPattern, "rule could not be parsed");
        if (g_mod.text.hi && g_mod.pdata) {
            execute(progs, g_cache.addr, g_cache.status, true);
        } else {
            for (Prog& p : progs)
                if (!p.done) finish(p, Status::NotFound, "no .text or .pdata in the image");
        }
        for (size_t i = 0; i < kEntryCount; ++i) {
            const Prog& p = progs[i];
            Status s = p.status;
            const char* why = p.detail;
            uintptr_t a = 0;
            if (s == Status::Ok) {
                s = kind_check(kEntries[i].kind, p.c.front(), why);
                if (s == Status::Ok) a = abs_of(p.c.front());
            }
            g_cache.addr[i] = a;
            g_cache.status[i] = s;
            g_cache.detail[i] = why;
        }
        QueryPerformanceCounter(&t1);
        g_cache.ms = 1000.0 * static_cast<double>(t1.QuadPart - t0.QuadPart) / static_cast<double>(f.QuadPart);
        g_cache.done = true;
    }
    ReleaseSRWLockExclusive(&g_lock);
}

Result fail(Status s, const char* why) {
    Result r;
    r.status = s;
    r.detail = why;
    return r;
}

Result ok(uintptr_t a, How how, const char* why) {
    Result r;
    r.address = a;
    r.status = Status::Ok;
    r.how = how;
    r.detail = why;
    return r;
}

Result scan_pattern(const Pattern& p, int offset, int rel32_at) {
    if (!p.ok) return fail(Status::BadPattern, "pattern could not be parsed");
    mod();
    if (!g_mod.text.hi) return fail(Status::NotFound, "no .text section");
    if (!has_anchor(p)) return fail(Status::BadPattern, "pattern needs two known bytes in a row");
    std::vector<uint32_t> hits;
    std::vector<ScanReq> reqs{{&p, &hits, 'P', 0}};
    multi_scan(g_mod.text, reqs);
    if (hits.empty()) return fail(Status::NotFound, "pattern matches nothing");
    if (hits.size() > 1) return fail(Status::Ambiguous, "pattern matches more than once");
    int64_t a = static_cast<int64_t>(hits[0]) + offset;
    uint32_t t;
    if (rel32_at >= 0) {
        if (!rel_target(a + rel32_at, 0, t)) return fail(Status::NotFound, "rel32 target outside the image");
        a = t;
    }
    if (a < 0 || a >= g_mod.size) return fail(Status::NotFound, "outside the image");
    return ok(abs_of(static_cast<uint32_t>(a)), How::Pattern, "unique pattern match");
}

}  // namespace

// ---------------------------------------------------------------------------------------------

void bind_module(uintptr_t image_base) {
    AcquireSRWLockExclusive(&g_lock);
    load(image_base);
    ReleaseSRWLockExclusive(&g_lock);
}

Build current_build() { return mod().build; }

const char* build_name(Build b) {
    size_t i = static_cast<size_t>(b);
    if (i == 0 || i > sizeof(kBuilds) / sizeof(kBuilds[0])) return "unknown";
    return kBuilds[i - 1].name;
}

const char* status_name(Status s) {
    switch (s) {
    case Status::Ok: return "Ok";
    case Status::NotInMap: return "NotInMap";
    case Status::CheckFailed: return "CheckFailed";
    case Status::Ambiguous: return "Ambiguous";
    case Status::NotFound: return "NotFound";
    case Status::BadPattern: return "BadPattern";
    }
    return "?";
}

size_t resolve_all(double* milliseconds) {
    ensure_resolved();
    size_t n = 0;
    for (size_t i = 0; i < kEntryCount; ++i) n += g_cache.status[i] == Status::Ok ? 1 : 0;
    if (milliseconds) *milliseconds = g_cache.ms;
    return n;
}

Result resolve(const char* name, bool allow_hooked) {
    const int i = name ? entry_index(name) : -1;
    if (i < 0) return fail(Status::NotInMap, "no such name in the map");
    ensure_resolved();
    if (g_cache.status[i] != Status::Ok) return fail(g_cache.status[i], g_cache.detail[i]);
    const uintptr_t a = g_cache.addr[i];
    if (kEntries[i].kind == Kind::Function && hook_len(rva_in(a))) {
        if (!allow_hooked) return fail(Status::CheckFailed, "starts with a jump: hooked by another mod?");
        return ok(a, How::Map, "hooked by another mod (found by its rule)");
    }
    return ok(a, How::Map, g_cache.detail[i]);
}

Result resolve_or_scan(const char* name, const char* pattern, int offset, int rel32_at) {
    Result r = resolve(name);
    if (r || r.status != Status::NotInMap || !pattern) return r;
    return scan_pattern(parse_pattern(pattern), offset, rel32_at);
}

Result scan(const char* pattern, int offset, int rel32_at) {
    return scan_pattern(parse_pattern(pattern), offset, rel32_at);
}

void scan_batch(const char* const* patterns, Result* results, size_t count, const uintptr_t* call_targets) {
    mod();
    std::vector<Pattern> parsed(count);
    std::vector<std::vector<uint32_t>> hits(count);
    std::vector<ScanReq> requests;
    for (size_t i = 0; i < count; ++i) {
        parsed[i] = parse_pattern(patterns[i]);
        if (!parsed[i].ok || !has_anchor(parsed[i])) {
            results[i] = fail(Status::BadPattern, "pattern needs two known bytes in a row");
            continue;
        }
        const auto callee = call_targets ? rva_in(call_targets[i]) : 0;
        if (call_targets && !callee) continue;
        requests.push_back({&parsed[i], &hits[i], 'P', 0, callee});
    }
    multi_scan(g_mod.text, requests);
    for (size_t i = 0; i < count; ++i) {
        if (results[i].status == Status::BadPattern) continue;
        const auto& candidates = hits[i];
        if (candidates.empty()) results[i] = fail(Status::NotFound, "no matching instruction");
        else if (candidates.size() != 1) results[i] = fail(Status::Ambiguous, "more than one matching instruction");
        else results[i] = ok(abs_of(candidates.front()), How::Pattern, "unique instruction match");
    }
}

void run_rules(const char* const* rules, size_t count, Result* out) {
    if (!rules || !out) return;
    mod();
    bool needs_map = false;
    std::vector<Prog> progs(count);
    for (size_t i = 0; i < count; ++i) {
        if (!parse_rule(rules[i], progs[i])) { finish(progs[i], Status::BadPattern, "rule could not be parsed"); continue; }
        for (const Step& s : progs[i].steps) needs_map |= s.dep >= 0;
    }
    if (needs_map) ensure_resolved();
    AcquireSRWLockExclusive(&g_lock);
    if (g_mod.text.hi && g_mod.pdata) execute(progs, g_cache.addr, g_cache.status, false);
    ReleaseSRWLockExclusive(&g_lock);
    for (size_t i = 0; i < count; ++i) {
        Prog& p = progs[i];
        if (!p.done) finish(p, Status::NotFound, "no .text or .pdata in the image");
        out[i] = p.status == Status::Ok ? ok(abs_of(p.c.front()), How::Pattern, p.detail) : fail(p.status, p.detail);
    }
}

Result run_rule(const char* rule) {
    Result r;
    run_rules(&rule, 1, &r);
    return r;
}

bool pattern_at(uintptr_t address, const char* pattern) {
    mod();
    const uint32_t r = rva_in(address);
    return r && match(r, parse_pattern(pattern));
}

bool bytes_are(uintptr_t address, const void* expected, size_t len) {
    mod();
    const uint32_t r = rva_in(address);
    return expected && r && in_img(r, len) && std::memcmp(at(r), expected, len) == 0;
}

size_t entry_count() { return kEntryCount; }
const char* entry_name(size_t i) { return i < kEntryCount ? kEntries[i].name : nullptr; }
const char* entry_rule(size_t i) { return i < kEntryCount ? kEntries[i].rule : nullptr; }

uint32_t rva_of(uintptr_t address) {
    mod();
    return rva_in(address);
}

// ---- reflection -----------------------------------------------------------------------------

namespace {

// rip-relative lea/mov of a 64-bit register: REX.W (48/4C) op modrm(rip) disp32
bool rip_insn(uint32_t i, uint8_t op, uint32_t& target, int& reg) {
    if (!in_img(i, 7)) return false;
    const uint8_t* c = at(i);
    if ((c[0] != 0x48 && c[0] != 0x4C) || c[1] != op || (c[2] & 0xC7) != 0x05) return false;
    reg = ((c[2] >> 3) & 7) | (c[0] == 0x4C ? 8 : 0);
    return rel_target(i + 3, 0, target);
}

// Every candidate a rule ends with, unique or not (empty if it cannot be parsed).
std::vector<uint32_t> all_candidates(const std::string& rule) {
    Prog p;
    if (!parse_rule(rule.c_str(), p)) return {};
    std::vector<Prog> progs{std::move(p)};
    AcquireSRWLockExclusive(&g_lock);
    execute(progs, g_cache.addr, g_cache.status, false);
    ReleaseSRWLockExclusive(&g_lock);
    return progs[0].c;
}

// The vtable a constructor stores first: lea r, [rip+V] ; mov [rX], r (a member's lea may come
// in between).
uint32_t vtable_store(uint32_t fn) {
    std::vector<Section> fr;
    function_ranges(fn, fr);
    for (const Section& s : fr)
        for (uint32_t i = s.lo; i + 10 <= s.hi; ++i) {
            uint32_t v, t;
            int reg;
            if (!rip_insn(i, 0x8D, v, reg) || !in_sec(v, g_mod.rdata)) continue;
            // up to three instructions in between that leave the vtable's register alone: a
            // member's address (lea r, [r + disp]) or a zeroed argument (xor r32, r32)
            uint32_t k = i + 7;
            for (int skip = 0; skip < 3 && in_img(k, 7); ++skip) {
                const uint8_t* l = at(k);
                const bool rex = (l[0] & 0xF0) == 0x40;
                const uint8_t* o = rex ? l + 1 : l;
                const int mod = o[1] >> 6, dst = ((o[1] >> 3) & 7) | ((rex && (l[0] & 4)) ? 8 : 0);
                if (rex && (l[0] & 8) && o[0] == 0x8D && (o[1] & 7) != 4 && (mod == 1 || mod == 2) && dst != reg)
                    k += mod == 1 ? 4 : 7;
                else if ((o[0] == 0x31 || o[0] == 0x33) && mod == 3 && ((o[1] >> 3) & 7) == (o[1] & 7) && dst != reg)
                    k += rex ? 3 : 2;
                else
                    break;
            }
            if (!in_img(k, 3)) continue;
            const uint8_t* m = at(k);
            if (((m[0] & 0xFB) != 0x48 && (m[0] & 0xFA) != 0x48) || m[1] != 0x89) continue;
            const int src = ((m[2] >> 3) & 7) | ((m[0] & 4) ? 8 : 0);
            const int rm = m[2] & 7;
            if ((m[2] & 0xC0) != 0 || rm == 4 || rm == 5 || src != reg) continue;
            if (ptr_at(v, t) && in_sec(t, g_mod.text)) return v;
        }
    return 0;
}

}  // namespace

ClassSites class_sites(const char* class_name) {
    ClassSites cs;
    if (!class_name || !*class_name || std::strchr(class_name, '|')) {
        cs.status = Status::BadPattern;
        cs.detail = "no class name";
        return cs;
    }
    mod();
    // GetPrivateStaticClass passes the class's UTF-16 name as its second argument (lea rdx).
    // Another function can pass the same name; StaticClass is the one that starts by reading its
    // class global (mov rax, [rip+G]) and passes &G on (lea r8).
    const std::string base = std::string("W") + class_name + "|R|-3|?48 8D 15|F";
    std::vector<uint32_t> roots = all_candidates(base);
    std::sort(roots.begin(), roots.end());
    roots.erase(std::unique(roots.begin(), roots.end()), roots.end());
    uint32_t sc = 0, sc_load = 0, sc_global = 0;
    int shaped = 0;
    for (uint32_t fn : roots) {
        uint32_t g = 0, g2 = 0, load = 0;
        int reg;
        std::vector<Section> fr;
        fragments(fn, fr);
        for (uint32_t i = fn; i < fn + 0x20 && !load; ++i)
            if (rip_insn(i, 0x8B, g, reg) && reg == 0) load = i;
        bool passes = false;
        for (const Section& s : fr)
            for (uint32_t i = s.lo; i + 7 <= s.hi && !passes; ++i)
                passes = load && rip_insn(i, 0x8D, g2, reg) && reg == 8 && g2 == g;
        if (!load || !passes || !in_sec(g, g_mod.data)) continue;
        ++shaped;
        sc = fn;
        sc_load = load;
        sc_global = g;
    }
    if (roots.empty()) { cs.detail = "no code passes the class name to GetPrivateStaticClass"; return cs; }
    if (shaped != 1) {
        cs.status = shaped ? Status::Ambiguous : Status::CheckFailed;
        cs.detail = shaped ? "more than one StaticClass for that name"
                           : "StaticClass does not read and register one class global";
        return cs;
    }
    cs.static_class_fn = abs_of(sc);
    cs.class_load_site = abs_of(sc_load);
    cs.class_global = abs_of(sc_global);
    // From its call to GetPrivateStaticClass: StaticRegisterNatives (4th argument, lea r9) and
    // InternalConstructor (10th argument: lea rax, [rip+C] ; mov [rsp+48h], rax).
    uint32_t reg_natives = 0, ctor = 0;
    {
        std::vector<Section> fr;
        fragments(sc, fr);
        int n_reg = 0, n_ctor = 0;
        for (const Section& s : fr)
            for (uint32_t i = s.lo; i + 7 <= s.hi; ++i) {
                uint32_t v;
                int reg;
                if (!rip_insn(i, 0x8D, v, reg) || !in_sec(v, g_mod.text)) continue;
                if (reg == 9 && v != reg_natives) { ++n_reg; reg_natives = v; }
                const uint8_t* m = at(i + 7);
                if (reg == 0 && in_img(i + 7, 5) && m[0] == 0x48 && m[1] == 0x89 && m[2] == 0x44 && m[3] == 0x24 &&
                    m[4] == 0x48 && v != ctor) { ++n_ctor; ctor = v; }
            }
        if (n_reg != 1) reg_natives = 0;
        if (n_ctor != 1) ctor = 0;
    }
    if (reg_natives) {
        // StaticRegisterNatives loads its table (lea) and its count (mov r32, imm32) just after.
        // Tables of different classes can follow straight on, so the count bounds the run. A
        // short table can be unrolled instead: each entry's name read with mov r, [rip+T+16k].
        cs.register_natives_fn = abs_of(reg_natives);
        std::vector<Section> fr;
        fragments(reg_natives, fr);
        uint32_t site = 0, table = 0;
        int tables = 0;
        std::vector<std::pair<uint32_t, uint32_t>> loads;  // {entry, site}
        for (const Section& s : fr)
            for (uint32_t i = s.lo; i + 7 <= s.hi; ++i) {
                uint32_t v;
                int reg;
                if (rip_insn(i, 0x8D, v, reg) && in_sec(v, g_mod.rdata) && native_pair_at(v) && v != table) {
                    ++tables;
                    site = i;
                    table = v;
                } else if (rip_insn(i, 0x8B, v, reg) && in_sec(v, g_mod.rdata) && pair_at(v, true)) {
                    loads.push_back({v, i});
                }
            }
        if (tables == 1) {
            uint32_t run = 0;
            while (run < 4096 && pair_at(table + 16 * run, true)) ++run;
            uint32_t declared = 0;
            for (uint32_t j = site + 7; j < site + 7 + 16 && !declared && in_img(j, 6); ++j) {
                const uint8_t* c = at(j);
                uint32_t imm = 0;
                if (c[0] >= 0xB8 && c[0] <= 0xBF) std::memcpy(&imm, c + 1, 4);
                else if (c[0] == 0x41 && c[1] >= 0xB8 && c[1] <= 0xBF) std::memcpy(&imm, c + 2, 4);
                if (imm >= 1 && imm <= run) declared = imm;
            }
            cs.natives_table = abs_of(table);
            cs.natives_count = declared ? declared : run;
            cs.natives_lea_site = abs_of(site);
        } else if (!tables && !loads.empty()) {
            std::sort(loads.begin(), loads.end());
            loads.erase(std::unique(loads.begin(), loads.end(),
                                    [](const auto& x, const auto& y) { return x.first == y.first; }),
                        loads.end());
            if (native_pair_at(loads[0].first)) {
                uint32_t n = 1;
                while (n < loads.size() && loads[n].first == loads[0].first + 16 * n) ++n;
                cs.natives_table = abs_of(loads[0].first);
                cs.natives_count = n;
                cs.natives_lea_site = abs_of(loads[0].second);
            }
        }
    }
    {
        // FClassParams starts with ClassNoRegisterFunc: StaticClass itself or, where the compiler
        // kept a separate one, a thunk that only calls or jumps to it (a subclass's StaticClass
        // calls it too, so only tiny functions count). Keep the one pointer site whose function
        // link info checks out.
        std::vector<uint32_t> fns{sc};
        auto params_at = [&](const std::vector<uint32_t>& f, uint32_t& cp_out, uint32_t& li_out, uint32_t& n_out) {
            std::vector<std::vector<uint32_t>> hits(f.size());
            std::vector<RefReq> reqs;
            for (size_t i = 0; i < f.size(); ++i) reqs.push_back({f[i], 0, &hits[i]});
            qword_scan(reqs);
            int count = 0;
            for (const auto& h : hits)
                for (uint32_t cp : h) {
                    uint32_t li;
                    if (!ptr_at(cp + 0x20, li) || !in_sec(li, g_mod.rdata)) continue;
                    // the next class's table can follow straight on: read only the declared count
                    const uint32_t declared = static_cast<uint32_t>(u64(cp + 0x38) >> 32);
                    uint32_t n = 0;
                    while (n < declared && n < 4096 && pair_at(li + 16 * n, false)) ++n;
                    if (!n || n != declared || cp == cp_out) continue;
                    ++count;
                    cp_out = cp;
                    li_out = li;
                    n_out = n;
                }
            return count;
        };
        uint32_t found_cp = 0, found_li = 0, found_n = 0;
        int count = params_at(fns, found_cp, found_li, found_n);
        if (!count) {
            fns.clear();
            for (uint32_t pos : all_candidates(base + "|R")) {
                uint32_t to = 0;
                if (!rel_target(pos, 0, to) || to != sc) continue;  // not another function passing the name
                const uint32_t insn = pos - 1;
                if (at(insn)[0] == 0xE9 && is_function_start(insn)) { fns.push_back(insn); continue; }
                const RUNTIME_FUNCTION* rf = root_of(pos);
                if (rf && rf->EndAddress - rf->BeginAddress <= 0x20) fns.push_back(rf->BeginAddress);
            }
            found_cp = found_li = found_n = 0;
            count = fns.empty() ? 0 : params_at(fns, found_cp, found_li, found_n);
        }
        if (count == 1) {
            cs.class_params = abs_of(found_cp);
            cs.link_info = abs_of(found_li);
            cs.link_count = found_n;
        }
    }
    if (ctor) {
        cs.class_constructor = abs_of(ctor);
        // InternalConstructor<T> calls T's constructor, which stores the vtable after its base
        // constructor returns.
        uint32_t fn = ctor;
        for (int depth = 0; depth < 3 && !cs.vtable && fn; ++depth) {
            if (uint32_t v = vtable_store(fn)) { cs.vtable = abs_of(v); break; }
            std::vector<uint32_t> calls;
            call_sites(fn, calls);
            fn = calls.empty() ? 0 : call_target(calls.back());
        }
    }
    cs.status = Status::Ok;
    cs.detail = "found by its registered name";
    return cs;
}

NativeSite native(const ClassSites& cs, const char* function_name) {
    NativeSite n;
    if (!cs || !cs.natives_table) { n.detail = "the class has no natives table"; return n; }
    if (!function_name) { n.status = Status::BadPattern; n.detail = "no function name"; return n; }
    mod();
    const uint32_t t = rva_in(cs.natives_table);
    for (uint32_t i = 0; i < cs.natives_count; ++i) {
        uint32_t name, fn;
        if (!pair_at(t + 16 * i, true, &name, &fn)) break;
        if (!ident_string(name, function_name)) continue;
        n.pair = abs_of(t + 16 * i);
        n.name = abs_of(name);
        n.exec = abs_of(fn);
        n.status = Status::Ok;
        n.detail = "found in the class's natives table";
        return n;
    }
    n.detail = "the name is not in the class's natives table";
    return n;
}

FunctionSite function(const ClassSites& cs, const char* function_name) {
    FunctionSite f;
    if (!cs || !cs.link_info) { f.detail = "the class has no function link info"; return f; }
    if (!function_name) { f.status = Status::BadPattern; f.detail = "no function name"; return f; }
    mod();
    const uint32_t li = rva_in(cs.link_info);
    for (uint32_t i = 0; i < cs.link_count; ++i) {
        uint32_t name, ctor;
        if (!pair_at(li + 16 * i, false, &name, &ctor)) break;
        if (!ident_string(name, function_name)) continue;
        f.link_entry = abs_of(li + 16 * i);
        f.constructor = abs_of(ctor);
        // Z_Construct_UFunction: mov rax,[rip+C]; test; jne; lea rdx,[rip+Params]; lea rcx,[rip+C]; call
        uint32_t c1 = 0, c2 = 0, params = 0, load = 0, pname;
        int reg;
        for (uint32_t k = ctor; k < ctor + 0x40; ++k) {
            uint32_t t;
            if (!load && rip_insn(k, 0x8B, t, reg) && reg == 0) { load = k; c1 = t; }
            else if (load && !params && rip_insn(k, 0x8D, t, reg) && reg == 2) params = t;
            else if (params && !c2 && rip_insn(k, 0x8D, t, reg) && reg == 1) c2 = t;
        }
        if (!load || !params || !c2) { f.status = Status::CheckFailed; f.detail = "the function's constructor has an unexpected shape"; return f; }
        if (c1 != c2 || !in_sec(c1, g_mod.data)) { f.status = Status::CheckFailed; f.detail = "the cache global does not check out"; return f; }
        if (!ptr_at(params + 0x10, pname) || pname != name) { f.status = Status::CheckFailed; f.detail = "FFunctionParams names another function"; return f; }
        f.cache_load_site = abs_of(load);
        f.cache_global = abs_of(c1);
        f.params = abs_of(params);
        f.parms_size = static_cast<uint32_t>(u64(params + 0x28));
        f.function_flags = static_cast<uint32_t>(u64(params + 0x40));
        f.status = Status::Ok;
        f.detail = "found in the class's function link info";
        return f;
    }
    f.detail = "the name is not in the class's function link info";
    return f;
}

namespace {
TableRun table_with(const char* const* names, size_t n, bool natives) {
    TableRun t;
    if (!names || !n) { t.status = Status::BadPattern; t.detail = "no names"; return t; }
    for (size_t k = 0; k < n; ++k)
        if (!names[k] || std::strlen(names[k]) < 2 || std::strchr(names[k], '|')) {
            t.status = Status::BadPattern;
            t.detail = "bad name";
            return t;
        }
    mod();
    // every pair that points at the first name
    const std::vector<uint32_t> found = all_candidates(std::string("S") + names[0] + "|Q");
    auto is_pair = [&](uint32_t r) { return natives ? native_pair_at(r) : link_pair_at(r); };
    // The pairs around each hit, as one contiguous run: the compiler often puts one class's
    // table right after another's, so a run can hold several tables.
    std::vector<std::pair<uint32_t, uint32_t>> region;  // [lo, hi)
    for (uint32_t q : found) {
        const uint32_t pr = natives ? q : q - 8;
        if (!is_pair(pr)) continue;
        bool seen = false;
        for (const auto& g : region) seen = seen || (pr >= g.first && pr < g.second);
        if (seen) continue;
        uint32_t lo = pr, hi = pr + 16;
        while (lo >= 16 && pr - lo < 16 * 4096 && is_pair(lo - 16)) lo -= 16;
        while (hi - pr < 16 * 4096 && is_pair(hi)) hi += 16;
        region.push_back({lo, hi});
    }
    // Where each table starts and ends. A natives table starts where code reads it
    // (RegisterNatives) and runs to the next start; a link info table starts where a class's
    // FClassParams points (+0x20) and holds the class's declared NumFunctions (+0x3C).
    std::vector<std::pair<uint32_t, uint32_t>> tables;
    {
        std::vector<std::vector<uint32_t>> hits;
        std::vector<RefReq> reqs;
        size_t total = 0;
        for (const auto& g : region) total += (g.second - g.first) / 16;
        hits.resize(total);
        size_t k = 0;
        for (const auto& g : region)
            for (uint32_t a = g.first; a < g.second; a += 16) reqs.push_back({a, 0, &hits[k++]});
        std::vector<RefReq> copy = reqs;
        natives ? ref_scan(copy) : qword_scan(copy);
        k = 0;
        for (const auto& g : region) {
            std::vector<uint32_t> starts;
            std::vector<uint32_t> ends;
            for (uint32_t a = g.first; a < g.second; a += 16, ++k) {
                for (uint32_t site : hits[k]) {
                    if (natives) { starts.push_back(a); break; }
                    const uint32_t declared = static_cast<uint32_t>(u64(site + 0x18) >> 32);
                    if (declared && declared < 4096 && a + 16 * declared <= g.second) {
                        starts.push_back(a);
                        ends.push_back(a + 16 * declared);
                        break;
                    }
                }
            }
            for (size_t i = 0; i < starts.size(); ++i) {
                const uint32_t end = natives ? (i + 1 < starts.size() ? starts[i + 1] : g.second) : ends[i];
                tables.push_back({starts[i], end});
            }
        }
    }
    uint32_t best = 0, best_count = 0;
    int runs = 0;
    for (const auto& tb : tables) {
        bool all = true;
        for (size_t k = 0; k < n && all; ++k) {
            bool has = false;
            for (uint32_t a = tb.first; a < tb.second && !has; a += 16) {
                uint32_t name;
                has = pair_at(a, natives, &name) && ident_string(name, names[k]);
            }
            all = has;
        }
        if (all && tb.first != best) { ++runs; best = tb.first; best_count = (tb.second - tb.first) / 16; }
    }
    if (!runs) { t.detail = "no table holds all the names"; return t; }
    if (runs > 1) { t.status = Status::Ambiguous; t.detail = "more than one table holds all the names"; return t; }
    t.base = abs_of(best);
    t.count = best_count;
    t.status = Status::Ok;
    t.detail = "the one table that holds all the names";
    return t;
}
}  // namespace

TableRun natives_with(const char* const* names, size_t n) { return table_with(names, n, true); }
TableRun link_info_with(const char* const* names, size_t n) { return table_with(names, n, false); }

// ---- live objects ---------------------------------------------------------------------------

namespace {
// Readable committed memory. During one public call every region seen is kept (sorted), so a
// walk over the object array or the name pool costs one VirtualQuery per region, not per read.
// Each public call starts with forget_regions(): memory freed between calls is queried again.
struct Region { uintptr_t lo, hi; };
thread_local std::vector<Region> seen;
thread_local size_t last_hit = 0;

void forget_regions() {
    seen.clear();
    last_hit = 0;
}

bool readable(uintptr_t a, size_t n) {
    if (a < 0x10000 || a + n < a) return false;
    if (last_hit < seen.size() && a >= seen[last_hit].lo && a + n <= seen[last_hit].hi) return true;
    auto it = std::upper_bound(seen.begin(), seen.end(), a, [](uintptr_t x, const Region& r) { return x < r.lo; });
    if (it != seen.begin() && a >= (it - 1)->lo && a < (it - 1)->hi) {
        last_hit = static_cast<size_t>(it - 1 - seen.begin());
        return a + n <= seen[last_hit].hi;
    }
    MEMORY_BASIC_INFORMATION mbi;
    if (!VirtualQuery(reinterpret_cast<const void*>(a), &mbi, sizeof(mbi))) return false;
    if (mbi.State != MEM_COMMIT || (mbi.Protect & (PAGE_NOACCESS | PAGE_GUARD)) || !mbi.Protect) return false;
    const uintptr_t lo = reinterpret_cast<uintptr_t>(mbi.BaseAddress), hi = lo + mbi.RegionSize;
    if (seen.size() < 65536) {
        it = std::upper_bound(seen.begin(), seen.end(), lo, [](uintptr_t x, const Region& r) { return x < r.lo; });
        last_hit = static_cast<size_t>(seen.insert(it, Region{lo, hi}) - seen.begin());
    }
    return a + n <= hi;
}

template <typename T>
bool rd(uintptr_t a, T& out) {
    if (!readable(a, sizeof(T))) return false;
    std::memcpy(&out, reinterpret_cast<const void*>(a), sizeof(T));
    return true;
}

// Unreal Engine 4.26 layouts. A wrong offset gives no match, never a bad read.
constexpr size_t kObjFlags = 0x08, kObjIndex = 0x0C, kObjClass = 0x10, kObjName = 0x18, kObjOuter = 0x20;
constexpr uint32_t kClassDefaultObject = 0x10;  // EObjectFlags::RF_ClassDefaultObject
constexpr size_t kFieldNext = 0x28, kStructSuper = 0x40, kStructChildren = 0x48, kStructChildProps = 0x50,
                 kStructSize = 0x58, kFuncFunc = 0xD8;
// FField (UE 4.25+): Owner +0x10, Next +0x20, NamePrivate +0x28; FProperty::Offset_Internal +0x4C
constexpr size_t kFFieldOwner = 0x10, kFFieldNext = 0x20, kFFieldName = 0x28, kPropOffset = 0x4C;
constexpr size_t kArrObjects = 0x10, kArrNum = 0x24, kItemSize = 0x18, kChunk = 64 * 1024;
// FNamePool: block pointers at +0x10. This game's name entries are 4-byte aligned, with 4 bytes
// before the usual 2-byte header (length << 6 | wide); see FName::ToString.
constexpr size_t kPoolBlocks = 0x10, kNameStride = 4, kNameHeader = 4;

// An FName: ComparisonIndex, then Number (0, or the suffix + 1: "Image_68" is "Image", 69).
struct Name { uint32_t index = 0, number = 0; };

uintptr_t g_pool = 0, g_array = 0, g_live_base = 0;
bool g_live_ready = false;

void live_init() {
    if (g_live_ready && g_live_base == mod().base) return;
    g_live_base = mod().base;
    const Result pool = resolve("ue.FNamePool"), arr = resolve("ue.GUObjectArray");
    g_pool = pool ? pool.address : 0;
    g_array = arr ? arr.address : 0;
    g_live_ready = true;
}

// A pool entry's text as UTF-8 (wide entries are UTF-16 in the pool), without the number.
bool entry_utf8(uint32_t idx, char* buf, size_t size, size_t& len) {
    buf[0] = 0;
    if (!g_pool) return false;
    const uint32_t block = idx >> 16;
    const size_t offset = static_cast<size_t>(idx & 0xFFFF) * kNameStride + kNameHeader;
    uintptr_t b = 0;
    uint16_t hdr = 0;
    if (block >= 8192 || !rd(g_pool + kPoolBlocks + sizeof(uintptr_t) * block, b) || !b) return false;
    if (!rd(b + offset, hdr)) return false;
    const size_t n = hdr >> 6;
    if (!n || n > 1024) return false;
    if (!(hdr & 1)) {
        if (n >= size || !readable(b + offset + 2, n)) return false;
        std::memcpy(buf, reinterpret_cast<const void*>(b + offset + 2), n);
        len = n;
    } else {
        if (!readable(b + offset + 2, 2 * n) || size < 2) return false;
        const int m = WideCharToMultiByte(CP_UTF8, 0, reinterpret_cast<const wchar_t*>(b + offset + 2),
                                          static_cast<int>(n), buf, static_cast<int>(size - 1), nullptr, nullptr);
        if (m <= 0) return false;
        len = static_cast<size_t>(m);
    }
    buf[len] = 0;
    return true;
}

bool name_of(uint32_t idx, uint32_t number, char* buf, size_t size) {
    size_t len = 0;
    if (!entry_utf8(idx, buf, size, len)) return false;
    if (number) {
        char suffix[16];
        const int n = std::snprintf(suffix, sizeof(suffix), "_%u", number - 1);
        if (n <= 0 || len + static_cast<size_t>(n) >= size) { buf[0] = 0; return false; }
        std::memcpy(buf + len, suffix, static_cast<size_t>(n) + 1);
    }
    return true;
}

// The name equals want (UTF-8) in full ("Image_68" is the entry "Image" with number 69).
bool name_eq(Name nm, const char* want, size_t want_len) {
    size_t base = want_len;
    if (nm.number) {
        char suffix[16];
        const int n = std::snprintf(suffix, sizeof(suffix), "_%u", nm.number - 1);
        if (n <= 0 || static_cast<size_t>(n) >= want_len ||
            std::memcmp(want + want_len - n, suffix, static_cast<size_t>(n)) != 0)
            return false;
        base = want_len - static_cast<size_t>(n);
    }
    char buf[4 * 1024 + 1];
    size_t len = 0;
    return entry_utf8(nm.index, buf, sizeof(buf), len) && len == base && std::memcmp(buf, want, len) == 0;
}

uintptr_t object_at(uintptr_t objects, int32_t i) {
    uintptr_t chunk = 0, obj = 0;
    if (!rd(objects + sizeof(uintptr_t) * (static_cast<size_t>(i) / kChunk), chunk) || !chunk) return 0;
    if (!rd(chunk + kItemSize * (static_cast<size_t>(i) % kChunk), obj)) return 0;
    return obj;
}

int32_t object_count() {
    int32_t n = 0;
    if (!g_array || !rd(g_array + kArrNum, n) || n < 0 || n > 16 * 1024 * 1024) return 0;
    return n;
}

// A class: not a default object, and its own class is Class or derives from it
// (BlueprintGeneratedClass, WidgetBlueprintGeneratedClass, ...).
bool is_class(uintptr_t o) {
    uint32_t flags = 0;
    uintptr_t meta = 0;
    if (!rd(o + kObjFlags, flags) || (flags & kClassDefaultObject) || !rd(o + kObjClass, meta)) return false;
    for (int depth = 0; meta && depth < 16; ++depth) {
        Name nm;
        if (!rd(meta + kObjName, nm)) return false;
        if (name_eq(nm, "Class", 5)) return true;
        if (!rd(meta + kStructSuper, meta)) return false;
    }
    return false;
}

// Classes found before, checked again on use: still in its slot of the object array, still
// named so and still a class.
struct KnownClass { std::string name; uintptr_t object; };
std::vector<KnownClass> g_known;

bool still_class(uintptr_t objects, uintptr_t o, const char* name, size_t len) {
    int32_t idx = -1;
    Name nm;
    return rd(o + kObjIndex, idx) && idx >= 0 && idx < object_count() && object_at(objects, idx) == o &&
           rd(o + kObjName, nm) && name_eq(nm, name, len) && is_class(o);
}

uintptr_t find_class(const char* class_name) {
    uintptr_t objects = 0;
    const int32_t n = object_count();
    if (!n || !rd(g_array + kArrObjects, objects) || !objects) return 0;
    const size_t len = std::strlen(class_name);
    for (KnownClass& k : g_known)
        if (k.name == class_name) {
            if (still_class(objects, k.object, class_name, len)) return k.object;
            k.object = 0;
        }
    for (int32_t i = 0; i < n; ++i) {
        const uintptr_t o = object_at(objects, i);
        Name nm;
        if (!o || !rd(o + kObjName, nm) || !name_eq(nm, class_name, len) || !is_class(o)) continue;
        for (KnownClass& k : g_known)
            if (k.name == class_name) { k.object = o; return o; }
        if (g_known.size() < 4096) g_known.push_back({class_name, o});
        return o;
    }
    return 0;
}
}  // namespace

// The live functions share one lock: they cache the pool and array addresses and the classes found.
SRWLOCK g_live_lock = SRWLOCK_INIT;

struct LiveCall {
    LiveCall() { AcquireSRWLockExclusive(&g_live_lock); live_init(); forget_regions(); }
    ~LiveCall() { forget_regions(); ReleaseSRWLockExclusive(&g_live_lock); }
};

bool live_name(uint32_t idx, char* buf, size_t size) { return live_name(idx, 0, buf, size); }

bool live_name(uint32_t idx, uint32_t number, char* buf, size_t size) {
    if (!buf || !size) return false;
    LiveCall lc;
    return name_of(idx, number, buf, size);
}

int32_t live_object_count() {
    LiveCall lc;
    return object_count();
}

uintptr_t live_find_instance(const char* class_name, const char* object_name, int32_t& cursor) {
    if (!class_name || cursor < 0) return 0;
    LiveCall lc;
    const auto cls = find_class(class_name);
    const auto count = object_count();
    uintptr_t objects{};
    if (!cls || !rd(g_array + kArrObjects, objects) || !objects) return 0;
    const auto len = object_name ? std::strlen(object_name) : 0;
    while (cursor < count) {
        const auto index = cursor++;
        const auto object = object_at(objects, index);
        uintptr_t type{};
        int32_t actualIndex{};
        uint32_t flags{};
        if (!object || !rd(object + kObjClass, type) || type != cls ||
            !rd(object + kObjIndex, actualIndex) || actualIndex != index ||
            !rd(object + kObjFlags, flags)) continue;
        if (!object_name) {
            if (!(flags & kClassDefaultObject)) return object;
        } else {
            Name name{};
            if (rd(object + kObjName, name) && name_eq(name, object_name, len)) return object;
        }
    }
    return 0;
}

bool live_object_valid(uintptr_t object) {
    LiveCall lc;
    std::int32_t index = -1;
    std::uintptr_t objects{}, chunk{}, stored{};
    std::uint32_t flags{};
    if (!object || !rd(object + kObjIndex, index) || index < 0 || index >= object_count() ||
        !rd(g_array + kArrObjects, objects) || !objects ||
        !rd(objects + sizeof(uintptr_t) * (static_cast<std::size_t>(index) / kChunk), chunk) ||
        !chunk) return false;
    const auto item = chunk + kItemSize * (static_cast<std::size_t>(index) % kChunk);
    constexpr std::uint32_t unreachableOrPendingKill = (1u << 28) | (1u << 29);
    return rd(item, stored) && stored == object && rd(item + sizeof(uintptr_t), flags) &&
           !(flags & unreachableOrPendingKill);
}

uintptr_t live_object_by_index(int32_t index, int32_t serial) {
    LiveCall lc;
    uintptr_t objects{}, chunk{}, object{};
    int32_t actualSerial{}, actualIndex{};
    uint32_t flags{};
    if (index < 0 || index >= object_count() || !rd(g_array + kArrObjects, objects) || !objects ||
        !rd(objects + sizeof(uintptr_t) * (static_cast<size_t>(index) / kChunk), chunk) || !chunk) return 0;
    const auto item = chunk + kItemSize * (static_cast<size_t>(index) % kChunk);
    constexpr uint32_t dead = (1u << 28) | (1u << 29);
    if (!rd(item, object) || !object || !rd(item + sizeof(uintptr_t), flags) || (flags & dead) ||
        !rd(object + kObjIndex, actualIndex) || actualIndex != index ||
        (serial && (!rd(item + 0x10, actualSerial) || serial != actualSerial))) return 0;
    return object;
}

void live_visit_objects(void (*visitor)(uintptr_t, void*), void* context) {
    LiveCall lc;
    const auto count = static_cast<size_t>(object_count());
    uintptr_t chunks{};
    if (!visitor || !count || !rd(g_array + kArrObjects, chunks) || !chunks) return;
    constexpr uint32_t dead = (1u << 28) | (1u << 29);
    for (size_t first = 0; first < count; first += kChunk) {
        uintptr_t chunk{};
        if (!rd(chunks + sizeof(uintptr_t) * (first / kChunk), chunk) || !chunk) continue;
        for (size_t index = first; index < std::min(count, first + kChunk); ++index) {
            const auto item = chunk + kItemSize * (index - first);
            uintptr_t object{};
            uint32_t flags{};
            if (rd(item, object) && object && rd(item + sizeof(uintptr_t), flags) && !(flags & dead)) {
                visitor(object, context);
            }
        }
    }
}

uintptr_t live_find_class(const char* class_name) {
    if (!class_name || !*class_name) return 0;
    LiveCall lc;
    return find_class(class_name);
}

uintptr_t live_find_function(const char* class_name, const char* function_name, uintptr_t* func) {
    if (func) *func = 0;
    if (!function_name || !class_name || !*class_name) return 0;
    LiveCall lc;
    const uintptr_t cls = find_class(class_name);
    uintptr_t f = 0;
    if (!cls || !rd(cls + kStructChildren, f)) return 0;
    const size_t len = std::strlen(function_name);
    for (int guard = 0; f && guard < 4096; ++guard) {
        Name nm;
        uintptr_t outer;
        if (!rd(f + kObjName, nm) || !rd(f + kObjOuter, outer)) return 0;
        if (outer == cls && name_eq(nm, function_name, len)) {
            if (func && !rd(f + kFuncFunc, *func)) *func = 0;
            return f;
        }
        if (!rd(f + kFieldNext, f)) return 0;
    }
    return 0;
}

int32_t live_property_offset(const char* class_name, const char* property_name) {
    if (!property_name || !class_name || !*class_name) return -1;
    LiveCall lc;
    uintptr_t st = find_class(class_name);
    const size_t len = std::strlen(property_name);
    for (int depth = 0; st && depth < 32; ++depth) {
        int32_t size = 0;
        uintptr_t p = 0, super = 0;
        if (!rd(st + kStructSize, size) || size <= 0 || !rd(st + kStructChildProps, p)) return -1;
        for (int guard = 0; p && guard < 4096; ++guard) {
            Name nm;
            uintptr_t owner;
            int32_t off;
            if (!rd(p + kFFieldName, nm) || !rd(p + kFFieldOwner, owner) || owner != st) return -1;
            if (name_eq(nm, property_name, len)) {
                if (!rd(p + kPropOffset, off) || off < 0 || off >= size) return -1;
                return off;
            }
            if (!rd(p + kFFieldNext, p)) return -1;
        }
        if (!rd(st + kStructSuper, super)) return -1;
        st = super;
    }
    return -1;
}

}  // namespace REBIRTH_ADDR_NAMESPACE
