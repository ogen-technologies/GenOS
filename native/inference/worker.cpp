// Source-locked llama.cpp CPU worker. No common/server, networking, tools,
// dynamic backend discovery, prompt logging or shell execution is linked here.
#include "llama.h"
#include "json-schema-to-grammar.h"
#include <array>
#include <cerrno>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <exception>
#include <stdexcept>
#include <unistd.h>
#include <time.h>
#include <sys/random.h>

// The production worker admits one statically linked CPU backend. These link
// wrappers remove upstream discovery/environment plugin loading from the call
// graph; absence of that CPU backend is an error rather than a plugin search.
extern "C" void __wrap_ggml_backend_load_all() {
    if (ggml_backend_reg_count() == 0) ggml_backend_register(ggml_backend_cpu_reg());
}
extern "C" void __wrap_ggml_backend_load_all_from_path(const char *) {
    __wrap_ggml_backend_load_all();
}

namespace {
constexpr size_t input_limit = 16384;
constexpr size_t schema_limit = 32768;
constexpr size_t wire_limit = input_limit + schema_limit + 16;
// Full typed Studio catalogue converts to 181133 bytes. This capacity retains
// every command instead of weakening/removing schema branches to fit 128 KiB.
constexpr size_t grammar_limit = 256 * 1024;
constexpr size_t output_limit = 16384;
constexpr int context_limit = 1024;
constexpr int output_limit_tokens = 128;
// Syntax only. Tool names, arguments, role/scope and consent remain the Rust
// broker's decision. This does not force a chosen tool or fabricate an answer.
constexpr const char *json_grammar=R"GBNF(root ::= object
value ::= object | array | string | number | ("true" | "false" | "null") ws
object ::= "{" ws (string ":" ws value ("," ws string ":" ws value)*)? "}" ws
array ::= "[" ws (value ("," ws value)*)? "]" ws
string ::= "\"" ([^"\\\x7F\x00-\x1F] | "\\" (["\\bfnrt] | "u" [0-9a-fA-F]{4}))* "\"" ws
number ::= "-"? ("0" | [1-9] [0-9]*) ("." [0-9]+)? ([eE] [+-]? [0-9]+)? ws
ws ::= [ \t\n\r]*
)GBNF";
struct Report {
    uint32_t magic = 0x4649474f; // OGIF little endian
    uint32_t version = 1;
    uint32_t status = 1;
    uint32_t tokens = 0;
    uint32_t bytes = 0;
    uint32_t reserved = 0;
    uint64_t load_us = 0;
    uint64_t prefill_us = 0;
    uint64_t decode_us = 0;
};
static_assert(sizeof(Report) == 48);
uint64_t clock_us() {
    timespec t{};
    if (clock_gettime(CLOCK_MONOTONIC, &t) != 0) return 0;
    return uint64_t(t.tv_sec) * 1000000 + uint64_t(t.tv_nsec) / 1000;
}
bool write_all(int fd, const void *data, size_t len) {
    auto p = static_cast<const uint8_t *>(data);
    while (len) {
        auto n = write(fd, p, len);
        if (n <= 0) return false;
        p += n; len -= size_t(n);
    }
    return true;
}
void erase(void *data, size_t len) {
    volatile auto p = static_cast<volatile uint8_t *>(data);
    while (len--) *p++ = 0;
}
void quiet(enum ggml_log_level, const char *, void *) {}
int bounded_option(const char *text, int a, int b) {
    int n=0;
    for (size_t i=0;text[i];++i) {
        if (i>=4 || text[i]<'0' || text[i]>'9') return 0;
        n=n*10+text[i]-'0';
    }
    return n==a || n==b ? n : 0;
}
bool private_fp_fixture() {
    if(read(0,nullptr,0)!=0||write(1,nullptr,0)!=0||getrandom(nullptr,0,0)!=0)return false;
    alignas(32) const std::array<uint64_t,4> expected={0xa12b34cd5678e901ULL,0x123456789abcdef0ULL,0x0908070605040302ULL,0xfedcba9876543210ULL};
    alignas(32) std::array<uint64_t,4> observed{};uint64_t x87=0;
#if defined(__AVX2__)
    asm volatile("fld1\n\tvmovdqu %[p],%%ymm15\n\tmov $50000000,%%ecx\n1:\tsub $1,%%ecx\n\tjnz 1b\n\tvmovdqu %%ymm15,%[v]\n\tfstpl %[x]"
        :[v]"=m"(observed),[x]"=m"(x87):[p]"m"(expected):"rcx","ymm15","st","cc","memory");
    constexpr size_t bytes=32;
#else
    asm volatile("fld1\n\tmovdqu %[p],%%xmm15\n\tmov $50000000,%%ecx\n1:\tsub $1,%%ecx\n\tjnz 1b\n\tmovdqu %%xmm15,%[v]\n\tfstpl %[x]"
        :[v]"=m"(observed),[x]"=m"(x87):[p]"m"(expected):"rcx","xmm15","st","cc","memory");
    constexpr size_t bytes=16;
#endif
    return x87==0x3ff0000000000000ULL&&std::memcmp(expected.data(),observed.data(),bytes)==0;
}
}

int main(int argc, char **argv) {
    std::array<char, wire_limit + 1> input{};
    std::array<char, output_limit> output{};
    std::array<llama_token, context_limit> tokens{};
    Report report{};
    llama_model *model = nullptr;
    llama_context *context = nullptr;
    llama_sampler *sampler = nullptr;
    int result = 1;
    const bool isolation_fixture=argc==3&&std::strcmp(argv[2],"--isolation-fixture")==0;
    if (argc != 2 && argc != 4 && !isolation_fixture) return 64;
    // These are capacity bounds, never prompt truncation or removal of policy.
    const int context_tokens=argc==4?bounded_option(argv[2],768,1024):context_limit;
    const int output_tokens=argc==4?bounded_option(argv[3],64,128):output_limit_tokens;
    if (!context_tokens || !output_tokens) return 64;
    size_t input_bytes = 0;
    while (input_bytes < input.size()) {
        auto n = read(0, input.data() + input_bytes, input.size() - input_bytes);
        if (n < 0) return 65;
        if (n == 0) break;
        input_bytes += size_t(n);
    }
    if (input_bytes == 0 || input_bytes > wire_limit) return 65;
    // Explicit host laboratory command, never selected by the OS's fixed argv.
    // Its input/output is public schema, not a prompt or model generation.
    if (argc==2 && std::strcmp(argv[1],"--schema-fixture")==0) {
        try {
            if (input_bytes>schema_limit) return 65;
            const auto grammar=json_schema_to_grammar(common_json::parse(std::string(input.data(),input_bytes)),true);
            std::fprintf(stderr,"Public grammar bytes=%zu\n",grammar.size());
            if (grammar.size()>grammar_limit) return 65;
            return write_all(1,grammar.data(),grammar.size())?0:66;
        } catch(const std::exception &e) {
            std::fprintf(stderr,"Public schema rejected: %s\n",e.what());return 70;
        }
    }
    llama_log_set(quiet, nullptr);
    try {
        if (isolation_fixture&&!private_fp_fixture())throw std::runtime_error("private FP state");
        const char *prompt=input.data(); size_t prompt_bytes=input_bytes;
        std::string grammar_text=json_grammar;
        if (input_bytes>=16 && std::memcmp(input.data(),"OGIQ0001",8)==0) {
            uint32_t p=0,s=0;
            std::memcpy(&p,input.data()+8,4);std::memcpy(&s,input.data()+12,4);
            if (p==0 || p>input_limit || s==0 || s>schema_limit || size_t(p)+s+16!=input_bytes)
                throw std::runtime_error("request bounds");
            prompt=input.data()+16;prompt_bytes=p;
            auto schema=common_json::parse(std::string(input.data()+16+p,s));
            grammar_text=json_schema_to_grammar(schema,true);
            if (grammar_text.empty() || grammar_text.size()>grammar_limit) throw std::runtime_error("grammar bounds");
        } else if (input_bytes>input_limit) throw std::runtime_error("prompt bounds");
        llama_backend_init();
        auto mp = llama_model_default_params();
        mp.n_gpu_layers = 0;
        mp.load_mode = LLAMA_LOAD_MODE_MMAP;
        uint64_t started = clock_us();
        model = llama_model_load_from_file(argv[1], mp);
        report.load_us = clock_us() - started;
        if (!model) throw std::runtime_error("model");
        const auto *vocab = llama_model_get_vocab(model);
        auto cp = llama_context_default_params();
        cp.n_ctx = context_tokens;
        cp.n_batch = 128;
        cp.n_ubatch = 128;
        cp.n_threads = 1;
        cp.n_threads_batch = 1;
        context = llama_init_from_model(model, cp);
        if (!context) throw std::runtime_error("context");
        const auto count = llama_tokenize(vocab, prompt, int(prompt_bytes),
            tokens.data(), context_tokens - output_tokens, true, true);
        if (count <= 0 || count > context_tokens - output_tokens) throw std::runtime_error("tokens");
        erase(input.data(), input.size());
        started = clock_us();
        for (int at = 0; at < count; at += 128) {
            int n = count - at; if (n > 128) n = 128;
            auto batch = llama_batch_get_one(tokens.data() + at, n);
            if (llama_decode(context, batch) != 0) throw std::runtime_error("decode");
        }
        report.prefill_us = clock_us() - started;
        const int vocabulary = llama_vocab_n_tokens(vocab);
        if (vocabulary <= 0 || vocabulary > 512000) throw std::runtime_error("vocab");
        sampler=llama_sampler_chain_init(llama_sampler_chain_default_params());
        auto *grammar=llama_sampler_init_grammar(vocab,grammar_text.c_str(),"root");
        if (!sampler || !grammar) throw std::runtime_error("grammar");
        llama_sampler_chain_add(sampler,grammar);
        llama_sampler_chain_add(sampler,llama_sampler_init_greedy());
        bool completed=false;
        started = clock_us();
        for (int at = 0; at < output_tokens; ++at) {
            llama_token token=llama_sampler_sample(sampler,context,-1);
            if (llama_vocab_is_eog(vocab, token)) {completed=true;break;}
            auto n = llama_token_to_piece(vocab, token, output.data() + report.bytes,
                int(output.size() - report.bytes), 0, true);
            if (n < 0 || size_t(n) > output.size() - report.bytes) throw std::runtime_error("output");
            report.bytes += uint32_t(n); report.tokens++;
            auto batch = llama_batch_get_one(&token, 1);
            if (llama_decode(context, batch) != 0) throw std::runtime_error("decode");
        }
        report.decode_us = clock_us() - started;
        if (!completed) throw std::runtime_error("generation limit");
        report.status = 0; result = 0;
    } catch (const std::exception &) {
        report.status = 1; report.bytes = 0;
    } catch (...) {
        report.status = 2; report.bytes = 0;
    }
    if (sampler) llama_sampler_free(sampler);
    if (context) llama_free(context);
    if (model) llama_model_free(model);
    llama_backend_free();
    if (!write_all(1, &report, sizeof(report)) || !write_all(1, output.data(), report.bytes)) result = 66;
    erase(input.data(), input.size()); erase(output.data(), output.size()); erase(tokens.data(), sizeof(tokens));
    return result;
}
