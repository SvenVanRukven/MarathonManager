// Test double, NOT vendor headers or an ABI definition. The fake objects live
// in-process only. Never include this directory in a distribution or SDK build.
#ifndef MM_READER_TEST
#error "This header is for the isolated X2 reader test only"
#endif

#include <cstdint>
#include <ctime>

#define STDCALL
using mdp_time_t = int64_t;
constexpr int64_t MDP_SECOND = 1000000;
enum MDP_NOTIFY_TYPE { MDP_NOTIFY_SELECT, MDP_NOTIFY_INSERT, OTHER };
enum Event { mtaPassing };
struct passing_t {
    uint32_t loopid, transponderid;
    mdp_time_t utctime;
};
struct Fixture {
    void* context;
    bool connected = false;
    bool stale = false;
    void (*callback)(Fixture*, MDP_NOTIFY_TYPE, const passing_t**, uint32_t, void*) = nullptr;
};
using mdp_sdk_handle_t = Fixture*;
using mta_handle_t = Fixture*;
using mta_eventdata_handle_t = Fixture*;

inline auto mdp_sdk_alloc(const char*, void* ctx) { return new Fixture{ctx}; }
inline void mdp_sdk_dealloc(Fixture* f) { delete f; }
inline auto mta_handle_alloc(Fixture* f, void*) { return f; }
inline void mta_handle_dealloc(Fixture*, Fixture*) {}
inline bool mta_connect(Fixture* f, const char* host, const char* user, const char* pass, bool) {
    if (std::strcmp(host, "fixture.invalid") || std::strcmp(pass, "test-only")) return false;
    f->connected = true;
    f->stale = !std::strcmp(user, "slow-clock");
    return true;
}
inline void mta_disconnect(Fixture* f) { f->connected = false; }
inline bool mta_is_connected(Fixture* f) { return f->connected; }
inline bool mta_is_authenticated(Fixture* f) { return f->connected; }
inline bool mta_time_is_synced(Fixture* f) { return f->connected; }
inline auto mta_eventdata_handle_alloc_live(Fixture* f, void* ctx) { f->context = ctx; return f; }
inline auto mta_eventdata_handle_alloc_live_with_resend(Fixture* f, mdp_time_t from, void* ctx) {
    if (from <= 0) return static_cast<Fixture*>(nullptr);
    f->context = ctx;
    return f;
}
inline bool mta_eventdata_handle_dealloc(Fixture*, Fixture*) { return true; }
inline void mta_notify_passing(Fixture* f, decltype(Fixture::callback) cb) { f->callback = cb; }
inline bool mta_eventdata_subscribe(Fixture* f, Event e, uint32_t limit, bool cache) {
    return f->callback && e == mtaPassing && !cache && (limit == 0 || limit == UINT32_MAX);
}
inline mdp_time_t mta_time_get_utc(Fixture* f) {
    return (std::time(nullptr) - (f->stale ? 3600 : 0)) * MDP_SECOND;
}
inline char* mdp_get_time_as_strfstring(char* dest, size_t n, mdp_time_t at, const char* fmt) {
    const std::time_t seconds = at / MDP_SECOND;
    return std::strftime(dest, n, fmt, std::gmtime(&seconds)) ? dest : nullptr;
}
inline void mdp_sdk_messagequeue_process(Fixture* f, bool, mdp_time_t) {
    const auto now = mta_time_get_utc(f);
    const passing_t sector{4, 99, now};
    const passing_t line{7, 1001, now + 123456};
    const passing_t* records[] = {&sector, &line};
    f->callback(f, OTHER, records, 2, f->context);
    f->callback(f, MDP_NOTIFY_INSERT, records, 2, f->context);
    f->connected = false;
}
