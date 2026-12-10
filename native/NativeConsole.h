#pragma once

namespace reposer {

// Called on the Rebirth game thread after Studio has initialized its dispatcher.
bool installConsoleHandler(bool (*dispatch)(const wchar_t*));

}
