// Source-pinned Whisper CPU capsule. Input is explicit PCM, never a microphone
// opened by this worker. Capture permission/driver remains a Rust OS boundary.
#include "whisper.h"
#include "ggml-backend.h"
#include "ggml-cpu.h"
#include <array>
#include <cstdint>
#include <cstring>
#include <exception>
#include <stdexcept>
#include <vector>
#include <unistd.h>
extern "C" void __wrap_ggml_backend_load_all() {
    if (ggml_backend_reg_count()==0)ggml_backend_register(ggml_backend_cpu_reg());
}
extern "C" void __wrap_ggml_backend_load_all_from_path(const char*) {__wrap_ggml_backend_load_all();}
namespace {
constexpr uint32_t max_samples=30*16000;
constexpr size_t max_output=16384;
void erase(void *p,size_t n) {auto b=static_cast<volatile uint8_t*>(p);while(n--)*b++=0;}
bool transfer(int fd,void *p,size_t n,bool output) {
    auto b=static_cast<uint8_t*>(p);
    while(n) {auto x=output?write(fd,b,n):read(fd,b,n);if(x<=0)return false;b+=x;n-=size_t(x);}
    return true;
}
void quiet(enum ggml_log_level,const char*,void*){}
struct Response {uint32_t magic=0x5341474f,version=1,status=1,bytes=0;};
}
int main(int argc,char **argv) {
    if(argc!=2)return 64;
    std::array<uint32_t,4> header{};
    if(!transfer(0,header.data(),sizeof(header),false)||header[0]!=0x5141474f||header[1]!=1||header[2]==0||header[2]>max_samples||header[3]!=16000)return 65;
    std::vector<float> samples(header[2]);
    std::array<uint8_t,2048> pcm{};
    for(size_t at=0;at<samples.size();) {
        size_t n=samples.size()-at;if(n>pcm.size()/2)n=pcm.size()/2;
        if(!transfer(0,pcm.data(),n*2,false)) {erase(samples.data(),samples.size()*sizeof(float));erase(pcm.data(),pcm.size());return 65;}
        for(size_t i=0;i<n;++i) {uint16_t bits=uint16_t(pcm[2*i])|(uint16_t(pcm[2*i+1])<<8);samples[at+i]=float(int16_t(bits))/32768.0f;}
        at+=n;
    }
    char tail=0;
    if(read(0,&tail,1)!=0) {erase(samples.data(),samples.size()*sizeof(float));erase(pcm.data(),pcm.size());return 65;}
    whisper_log_set(quiet,nullptr);
    std::array<char,max_output> text{};Response result{};whisper_context *context=nullptr;
    try {
        auto cp=whisper_context_default_params();cp.use_gpu=false;
        context=whisper_init_from_file_with_params(argv[1],cp);
        if(!context)throw std::runtime_error("model");
        auto p=whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
        p.n_threads=1;p.translate=false;p.no_context=true;p.no_timestamps=true;
        p.print_realtime=false;p.print_progress=false;p.print_timestamps=false;
        p.language="auto";p.max_tokens=128;
        if(whisper_full(context,p,samples.data(),int(samples.size()))!=0)throw std::runtime_error("decode");
        const int segments=whisper_full_n_segments(context);
        if(segments<0||segments>128)throw std::runtime_error("segments");
        for(int i=0;i<segments;++i) {
            const char *part=whisper_full_get_segment_text(context,i);
            const size_t n=strnlen(part,max_output+1);
            if(n>max_output-result.bytes)throw std::runtime_error("output");
            std::memcpy(text.data()+result.bytes,part,n);result.bytes+=uint32_t(n);
        }
        result.status=0;
    }catch(...) {result.status=1;result.bytes=0;}
    if(context)whisper_free(context);
    const bool sent=transfer(1,&result,sizeof(result),true)&&transfer(1,text.data(),result.bytes,true);
    erase(samples.data(),samples.size()*sizeof(float));erase(pcm.data(),pcm.size());erase(text.data(),text.size());
    return sent&&result.status==0?0:1;
}
