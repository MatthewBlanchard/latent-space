// Local callback fixture. It never calls Steam or creates a usable credential.
#include "steam/steam_api_flat.h"
#include <cassert>
#include <cstring>

static int next;
static bool active;
static GetTicketForWebApiResponse_t event;
static int freed;
S_API ESteamAPIInitResult SteamAPI_InitFlat(SteamErrMsg *) { return k_ESteamAPIInitResult_OK; }
S_API void SteamAPI_Shutdown() { assert(!active); }
S_API HSteamPipe SteamAPI_GetHSteamPipe() { return 3; }
S_API ISteamUser *SteamAPI_SteamUser_v023() { return reinterpret_cast<ISteamUser *>(1); }
S_API ISteamUtils *SteamAPI_SteamUtils_v010() { return reinterpret_cast<ISteamUtils *>(2); }
S_API uint32 SteamAPI_ISteamUtils_GetAppID(ISteamUtils *) { return 123; }
S_API bool SteamAPI_ISteamUser_BLoggedOn(ISteamUser *) { return true; }
S_API uint64_steamid SteamAPI_ISteamUser_GetSteamID(ISteamUser *) { return freed<4 ? 1 : 2; }
S_API HAuthTicket SteamAPI_ISteamUser_GetAuthTicketForWebApi(ISteamUser *,const char *identity) {
    assert(!active && !strcmp(identity,"latent-space"));
    active=true;
    next=1;
    return 42;
}
S_API void SteamAPI_ISteamUser_CancelAuthTicket(ISteamUser *, HAuthTicket ticket) {
    assert(active && ticket==42);
    active=false;
}
S_API void SteamAPI_ManualDispatch_Init() {}
S_API void SteamAPI_ManualDispatch_RunFrame(HSteamPipe) {}
S_API bool SteamAPI_ManualDispatch_GetNextCallback(HSteamPipe pipe,CallbackMsg_t *msg) {
    assert(pipe==3);
    if (!next) return false;
    event.m_hAuthTicket = next==1 ? 41 : 42;
    event.m_eResult = k_EResultOK;
    event.m_cubTicket=3;
    memcpy(event.m_rgubTicket,"abc",3);
    msg->m_iCallback=GetTicketForWebApiResponse_t::k_iCallback;
    msg->m_pubParam=reinterpret_cast<uint8 *>(&event);
    msg->m_cubParam=sizeof(event);
    next=next==1?2:0;
    return true;
}
S_API void SteamAPI_ManualDispatch_FreeLastCallback(HSteamPipe) { ++freed; }
