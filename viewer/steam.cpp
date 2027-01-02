// One owner in the desktop process. Use the SDK's declarations and callback
// layout. Resolve symbols only from the copy embedded by the release packager.
#include "steam/steam_api_flat.h"
#include <dlfcn.h>
#include <sys/mman.h>
#include <unistd.h>
#include <cstdio>
#include <cstring>
#include <cstdlib>
#include <mutex>
static std::recursive_mutex guard;

#define STEAM_CALLS(X) \
    X(InitFlat) X(Shutdown) X(GetHSteamPipe) X(SteamUser_v023) X(SteamUtils_v010) \
    X(ISteamUtils_GetAppID) X(ISteamUser_BLoggedOn) X(ISteamUser_GetSteamID) \
    X(ISteamUser_GetAuthTicketForWebApi) X(ISteamUser_CancelAuthTicket) \
    X(ManualDispatch_Init) X(ManualDispatch_RunFrame) X(ManualDispatch_GetNextCallback) \
    X(ManualDispatch_FreeLastCallback)
#define DECLARE(name) static decltype(&SteamAPI_##name) name;
STEAM_CALLS(DECLARE)

static ISteamUser *user;
static HSteamPipe pipe_id;
static uint64 account;
static HAuthTicket handle;

extern "C" void astraorba_cancel() {
    std::lock_guard<std::recursive_mutex> lock(guard);
    if (handle) ISteamUser_CancelAuthTicket(user, handle);
    handle = 0;
}

static void shutdown_client() {
    std::lock_guard<std::recursive_mutex> lock(guard);
    astraorba_cancel();
    Shutdown();
    user = nullptr;
}

extern "C" bool astraorba_init(const unsigned char *image, size_t size, uint32 app) {
    std::lock_guard<std::recursive_mutex> lock(guard);
    const int fd = memfd_create("astraorba-steam", MFD_CLOEXEC);
    if (fd < 0) return false;
    char path[64];
    snprintf(path, sizeof(path), "/proc/self/fd/%d", fd);
    void *lib = write(fd, image, size) == (ssize_t)size ? dlopen(path, RTLD_NOW | RTLD_LOCAL) : nullptr;
    close(fd);
    if (!lib) return false;
#define LOAD(name) name = reinterpret_cast<decltype(name)>(dlsym(lib, "SteamAPI_" #name)); if (!name) return false;
    STEAM_CALLS(LOAD)
    if (InitFlat(nullptr) != k_ESteamAPIInitResult_OK) return false;
    atexit(shutdown_client);
    user = SteamUser_v023();
    auto utils = SteamUtils_v010();
    if (!user || !utils || ISteamUtils_GetAppID(utils) != app || !ISteamUser_BLoggedOn(user)) return false;
    account = ISteamUser_GetSteamID(user);
    pipe_id = GetHSteamPipe();
    ManualDispatch_Init();
    return account && pipe_id;
}

extern "C" bool astraorba_request() {
    std::lock_guard<std::recursive_mutex> lock(guard);
    astraorba_cancel();
    if (!user) return false;
    handle = ISteamUser_GetAuthTicketForWebApi(user, "astraorba");
    return handle != k_HAuthTicketInvalid;
}

// Zero means waiting. Negative means the original user or ticket is invalid.
extern "C" int astraorba_poll(unsigned char *out, size_t capacity) {
    std::lock_guard<std::recursive_mutex> lock(guard);
    if (!user) return -1;
    int result = 0;
    ManualDispatch_RunFrame(pipe_id);
    CallbackMsg_t msg;
    while (ManualDispatch_GetNextCallback(pipe_id, &msg)) {
        if (msg.m_iCallback == GetTicketForWebApiResponse_t::k_iCallback &&
            msg.m_cubParam == sizeof(GetTicketForWebApiResponse_t) && msg.m_pubParam) {
            GetTicketForWebApiResponse_t ticket;
            memcpy(&ticket, msg.m_pubParam, sizeof(ticket));
            if (handle && ticket.m_hAuthTicket == handle) {
                if (ticket.m_eResult != k_EResultOK || ticket.m_cubTicket <= 0 ||
                    size_t(ticket.m_cubTicket) > sizeof(ticket.m_rgubTicket) ||
                    size_t(ticket.m_cubTicket) > capacity) result = -1;
                else {
                    result = ticket.m_cubTicket;
                    memcpy(out, ticket.m_rgubTicket, result);
                }
            }
        }
        ManualDispatch_FreeLastCallback(pipe_id);
    }
    if (!ISteamUser_BLoggedOn(user) || ISteamUser_GetSteamID(user) != account) return -1;
    return result;
}
