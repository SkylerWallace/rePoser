#pragma once

#include <filesystem>

namespace reposer {

// Generate unversioned property schemas from the running game's reflection data.
// The caller must be on the game thread.
void writeMapping(const std::filesystem::path& output);

}
