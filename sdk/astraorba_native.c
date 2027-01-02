// Lua 5.4+, GNU C11. Use the same persistent child and launcher as C/C++.
#include "astraorba.h"
#include <lua.h>
#include <lauxlib.h>
#include <math.h>

#define CLIENT "astraorba.client"
#define OWNER "astraorba.json"
#define ARRAY "astraorba.array"
static char null_tag;

static int close_client(lua_State *L) {
    ls_close(luaL_checkudata(L, 1, CLIENT));
    return 0;
}

static int open_client(lua_State *L) {
    size_t n;
    const char *target = luaL_checklstring(L, 1, &n);
    luaL_argcheck(L, n && n == strlen(target), 1, "invalid target");
    ls_client *c = lua_newuserdatauv(L, sizeof *c, 0);
    if (ls_open(c, target)) return luaL_error(L, "%s", strerror(errno));
    luaL_setmetatable(L, CLIENT);
    return 1;
}

// Keep a root on Lua's close stack so conversion errors release the whole tree.
static int release(lua_State *L) {
    json_object **root = luaL_checkudata(L, 1, OWNER);
    json_object_put(*root);
    *root = NULL;
    return 0;
}

static int is_array(lua_State *L, int index) {
    if (lua_rawlen(L, index)) return 1;
    if (!lua_getmetatable(L, index)) return 0;
    luaL_getmetatable(L, ARRAY);
    int same = lua_rawequal(L, -1, -2);
    lua_pop(L, 2);
    return same;
}

// Attach each container before descending. Reject holes and mixed keys instead
// of silently dropping actions. No user-defined iteration or indexing.
static void append(lua_State *L, int index, json_object *parent, const char *key, int depth) {
    luaL_checkstack(L, 5, "SDK argument");
    if (depth > 48) luaL_error(L, "cyclic or deeply nested SDK argument");
    json_object *value = NULL;
    int array = 0;
    switch (lua_type(L, index)) {
    case LUA_TBOOLEAN: value = json_object_new_boolean(lua_toboolean(L, index)); break;
    case LUA_TNUMBER:
        if (lua_isinteger(L, index)) value = json_object_new_int64(lua_tointeger(L, index));
        else {
            double number = lua_tonumber(L, index);
            if (!isfinite(number)) luaL_error(L, "non-finite SDK number");
            value = json_object_new_double(number);
        }
        break;
    case LUA_TSTRING: {
        size_t n;
        const char *s = lua_tolstring(L, index, &n);
        if (n > INT_MAX) luaL_error(L, "SDK string too long");
        value = json_object_new_string_len(s, (int)n);
        break;
    }
    case LUA_TTABLE:
        array = is_array(L, index);
        value = array ? json_object_new_array() : json_object_new_object();
        break;
    case LUA_TLIGHTUSERDATA:
        if (lua_touserdata(L, index) != &null_tag) luaL_error(L, "invalid SDK pointer");
        break;
    default: luaL_error(L, "expected JSON value, got %s", luaL_typename(L, index));
    }
    if (key) json_object_object_add(parent, key, value);
    else json_object_array_add(parent, value);
    if (!lua_istable(L, index)) return;
    size_t len = lua_rawlen(L, index), count = 0;
    lua_pushnil(L);
    while (lua_next(L, index)) {
        if (array) {
            if (!lua_isinteger(L, -2) || lua_tointeger(L, -2) < 1 ||
                (uint64_t)lua_tointeger(L, -2) > len) luaL_error(L, "invalid SDK array key");
            count++;
        } else {
            if (lua_type(L, -2) != LUA_TSTRING) luaL_error(L, "expected string SDK object key");
            size_t n;
            const char *name = lua_tolstring(L, -2, &n);
            if (strlen(name) != n) luaL_error(L, "invalid SDK object key");
            append(L, lua_gettop(L), value, name, depth+1);
        }
        lua_pop(L, 1);
    }
    if (array && count != len) luaL_error(L, "sparse SDK array");
    for (size_t i = 1; i <= len; i++) {
        lua_rawgeti(L, index, i);
        append(L, lua_gettop(L), value, NULL, depth+1);
        lua_pop(L, 1);
    }
}

static void push_result(lua_State *L, json_object *v) {
    luaL_checkstack(L, 4, "SDK reply");
    switch (json_object_get_type(v)) {
    case json_type_null: lua_pushlightuserdata(L, &null_tag); break;
    case json_type_boolean: lua_pushboolean(L, json_object_get_boolean(v)); break;
    case json_type_int:
        if (json_object_get_uint64(v) > LUA_MAXINTEGER || json_object_get_int64(v) < LUA_MININTEGER)
            luaL_error(L, "SDK integer exceeds Lua range");
        lua_pushinteger(L, json_object_get_int64(v));
        break;
    case json_type_double: lua_pushnumber(L, json_object_get_double(v)); break;
    case json_type_string: lua_pushlstring(L, json_object_get_string(v), json_object_get_string_len(v)); break;
    case json_type_array:
        lua_newtable(L);
        luaL_setmetatable(L, ARRAY);
        for (size_t i = 0; i < json_object_array_length(v); i++) {
            push_result(L, json_object_array_get_idx(v, i));
            lua_rawseti(L, -2, i + 1);
        }
        break;
    case json_type_object:
        lua_newtable(L);
        json_object_object_foreach(v, name, item) {
            push_result(L, item);
            lua_setfield(L, -2, name);
        }
        break;
    }
}

static int call(lua_State *L) {
    ls_client *c = luaL_checkudata(L, 1, CLIENT);
    const char *method = luaL_checkstring(L, 2);
    if (!c->stream) return luaL_error(L, "SDK session closed");
    int n = lua_gettop(L);
    json_object **root = lua_newuserdatauv(L, sizeof *root, 0);
    *root = NULL;
    luaL_setmetatable(L, OWNER);
    lua_toclose(L, lua_gettop(L));
    *root = json_object_new_array();
    for (int i = 3; i <= n; i++) append(L, i, *root, NULL, 0);
    *root = ls_request(c, method, *root);
    if (*c->error) return luaL_error(L, "%s", c->error);
    if (*root) push_result(L, *root);
    else lua_pushnil(L);
    return 1;
}

static int empty_array(lua_State *L) {
    lua_newtable(L);
    luaL_setmetatable(L, ARRAY);
    return 1;
}

int luaopen_astraorba_native(lua_State *L) {
    luaL_checkversion(L);
    luaL_newmetatable(L, OWNER);
    lua_pushcfunction(L, release);
    lua_setfield(L, -2, "__close");
    lua_pop(L, 1);
    luaL_newmetatable(L, ARRAY);
    lua_pop(L, 1);
    luaL_newmetatable(L, CLIENT);
    static const luaL_Reg methods[] = {
        {"__gc", close_client}, {"__close", close_client}, {"close", close_client},
        {"open", open_client}, {"call", call}, {"array", empty_array}, {NULL, NULL}
    };
    luaL_setfuncs(L, methods, 0);
    lua_pushvalue(L, -1);
    lua_setfield(L, -2, "__index");
    lua_pushlightuserdata(L, &null_tag);
    lua_setfield(L, -2, "null");
    return 1;
}
