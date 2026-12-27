// Optional, read-only MYLAPS X2 SDK client. Public interface references:
// https://developer.mylaps.com/sdkdoc/sdk_languages_c.html
// https://developer.mylaps.com/sdkdoc/sdk_resenddata.html
// All vendor types, calling conventions and clock units come from the
// operator's installed SDK. No vendor code or network protocol is embedded.
#include <atomic>
#include <charconv>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <iostream>
#include <mutex>
#include <string>
#include <thread>

#ifdef _WIN32
#include <io.h>
#else
#include <unistd.h>
#endif

#include <MylapsSDK.h>

namespace {
struct Session {
    uint32_t loop = 0;
    bool failed = false;
    mdp_sdk_handle_t sdk = nullptr;
    mta_handle_t server = nullptr;
    mta_eventdata_handle_t live = nullptr;

    ~Session() {
        if (live) mta_eventdata_handle_dealloc(server, live);
        if (server) {
            mta_disconnect(server);
            mta_handle_dealloc(sdk, server);
        }
        if (sdk) mdp_sdk_dealloc(sdk);
    }
};

// Do not assume an epoch or local time zone for SDK ticks. Format the UTC
// calendar part with the SDK and retain microseconds for the desk's replay key.
bool timestamp(mdp_time_t utc, char (&out)[32]) {
    char calendar[32] = {};
    if (utc <= 0 || !mdp_get_time_as_strfstring(
            calendar, sizeof calendar, utc, "%Y-%m-%dT%H:%M:%S") ||
        std::strlen(calendar) != 19) return false;
    const auto us = static_cast<uint64_t>(utc % MDP_SECOND) * 1000000 / MDP_SECOND;
    return std::snprintf(out, sizeof out, "%s.%06uZ", calendar,
                         static_cast<unsigned>(us)) == 27;
}

void STDCALL on_passings(mta_eventdata_handle_t, MDP_NOTIFY_TYPE change,
                         const passing_t** rows, uint32_t count, void* context) {
    if (change != MDP_NOTIFY_INSERT && change != MDP_NOTIFY_SELECT) return;
    auto& session = *static_cast<Session*>(context);
    for (uint32_t i = 0; i < count; ++i) {
        const auto* p = rows[i];
        if (!p || p->loopid != session.loop || !p->transponderid) continue;
        char utc[32];
        if (!timestamp(p->utctime, utc) ||
            std::printf("{\"loop_id\":%u,\"transponder\":%u,\"time\":\"%s\"}\n",
                        static_cast<unsigned>(session.loop),
                        static_cast<unsigned>(p->transponderid), utc) < 0) {
            session.failed = true;
            break;
        }
    }
    if (std::fflush(stdout) != 0) session.failed = true;
}

bool subscribe_live(Session& session) {
    session.live = mta_eventdata_handle_alloc_live(session.server, &session);
    if (!session.live) return false;
    mta_notify_passing(session.live, on_passings);
    return mta_eventdata_subscribe(session.live, mtaPassing, 0, false);
}

bool subscribe_history(Session& session, uint64_t seconds_before_now) {
    if (session.live) {
        mta_eventdata_handle_dealloc(session.server, session.live);
        session.live = nullptr;
    }
    const auto now = mta_time_get_utc(session.server);
    const auto back = static_cast<mdp_time_t>(seconds_before_now) * MDP_SECOND;
    const auto from = now > back ? now - back : 1;
    session.live = mta_eventdata_handle_alloc_live_with_resend(session.server, from, &session);
    if (!session.live) return false;
    mta_notify_passing(session.live, on_passings);
    return mta_eventdata_subscribe(session.live, mtaPassing, UINT32_MAX, false);
}
} // namespace

int main() {
    // The desktop supplies these four lines over stdin, never as arguments.
    // Later RESEND lines ask the same process for passings since a moment before now.
    Session session;
    std::string host, user, password, loop;
    if (!std::getline(std::cin, host) || !std::getline(std::cin, user) ||
        !std::getline(std::cin, password) || !std::getline(std::cin, loop)) return 1;
    const char* end = loop.data() + loop.size();
    const auto parsed = std::from_chars(loop.data(), end, session.loop);
    if (parsed.ec != std::errc{} || parsed.ptr != end || !session.loop) return 1;

    session.sdk = mdp_sdk_alloc("MarathonManager", &session);
    if (!session.sdk) return 2;
    session.server = mta_handle_alloc(session.sdk, &session);
    if (!session.server || !mta_connect(session.server, host.c_str(), user.c_str(),
                                        password.c_str(), true)) return 3;
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(20);
    while (!mta_is_authenticated(session.server) || !mta_time_is_synced(session.server)) {
        if (std::chrono::steady_clock::now() > deadline) return 4;
        mdp_sdk_messagequeue_process(session.sdk, true, MDP_SECOND / 10);
    }

    if (!subscribe_live(session)) return 5;
    char utc[32];
    if (!timestamp(mta_time_get_utc(session.server), utc)) return 7;
    std::printf("X2-READY %s\n", utc);
    std::fflush(stdout);

    std::mutex pending_lock;
    uint64_t pending_seconds = 0;
    std::atomic<bool> pending{false};
    std::atomic<bool> stop{false};
    std::thread commands([&] {
        std::string line;
        while (!stop && std::getline(std::cin, line)) {
            constexpr char prefix[] = "RESEND ";
            if (line.rfind(prefix, 0) != 0) continue;
            uint64_t seconds = 0;
            const char* first = line.data() + sizeof(prefix) - 1;
            const char* last = line.data() + line.size();
            const auto parsed_seconds = std::from_chars(first, last, seconds);
            if (parsed_seconds.ec != std::errc{} || parsed_seconds.ptr != last || seconds == 0) {
                continue;
            }
            std::lock_guard<std::mutex> guard(pending_lock);
            pending_seconds = seconds;
            pending = true;
        }
    });

    while (!session.failed && mta_is_connected(session.server) &&
           mta_is_authenticated(session.server) && mta_time_is_synced(session.server)) {
        if (pending.exchange(false)) {
            uint64_t seconds = 0;
            {
                std::lock_guard<std::mutex> guard(pending_lock);
                seconds = pending_seconds;
            }
            if (!subscribe_history(session, seconds)) {
                session.failed = true;
                break;
            }
        }
        mdp_sdk_messagequeue_process(session.sdk, true, MDP_SECOND / 10);
    }
    // The command thread holds the stdin lock while blocked in getline.
    // Returning from main would then deadlock in stdio cleanup, and the desk
    // would never see the helper exit. Close stdin so that read ends, then join.
    stop = true;
#ifdef _WIN32
    _close(0);
#else
    close(STDIN_FILENO);
#endif
    if (commands.joinable()) commands.join();
    std::fflush(stdout);
    return session.failed ? 8 : 0;
}
