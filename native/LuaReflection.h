#pragma once

#include "Unreal.h"

struct lua_State;

namespace reposer {

void registerReflection(lua_State* state);
void pushObject(lua_State* state, unreal::Address object);
unreal::Address checkedObject(lua_State* state, int index);

}
