cmake_minimum_required(VERSION 3.13)
project(runner LANGUAGES CXX)

# Define the application target. To change its name, change BINARY_NAME in the
# top-level CMakeLists.txt, not the value here, or `flutter run` will no longer
# work.
#
# Any new source files that you add to the application should be added here.
add_executable(${BINARY_NAME}
  "main.cc"
  "my_application.cc"
  "${FLUTTER_MANAGED_DIR}/generated_plugin_registrant.cc"
)

# Apply the standard set of build settings. This can be removed for applications
# that need different build settings.
apply_standard_settings(${BINARY_NAME})

# Add preprocessor definitions for the application ID.
add_definitions(-DAPPLICATION_ID="${APPLICATION_ID}")

# libflutter_linux_gtk.so exports part of LLVM's libunwind (_Unwind_RaiseException
# and nine others). If it precedes libgcc_s in the global symbol lookup order,
# libstdc++ and Rust mix two unwinders and every C++ exception thrown by the
# native engine (DuckDB, SQLite) ends in std::terminate. Linking libgcc_s
# first makes the whole process use one consistent unwinder.
# Regression test: integration_test/engine_e2e_test.dart (SQL error path).
target_link_options(${BINARY_NAME} BEFORE PRIVATE
  "LINKER:--push-state,--no-as-needed" "-lgcc_s" "LINKER:--pop-state")

# Add dependency libraries. Add any application-specific dependencies here.
target_link_libraries(${BINARY_NAME} PRIVATE flutter)
target_link_libraries(${BINARY_NAME} PRIVATE PkgConfig::GTK)

target_include_directories(${BINARY_NAME} PRIVATE "${CMAKE_SOURCE_DIR}")
