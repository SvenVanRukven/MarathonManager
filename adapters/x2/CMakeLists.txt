cmake_minimum_required(VERSION 3.18)
project(marathon_x2 LANGUAGES CXX)

# Build only when the operator supplies the official SDK for this target.
# The SDK, import library and runtime are never bundled with the desk.
set(X2_INCLUDE_DIR "" CACHE PATH "Directory containing MYLAPS' MylapsSDK.h")
set(X2_LIBRARY "" CACHE FILEPATH "Matching MYLAPS SDK import/shared library")
if(NOT EXISTS "${X2_INCLUDE_DIR}/MylapsSDK.h" OR NOT EXISTS "${X2_LIBRARY}")
  message(FATAL_ERROR "Set X2_INCLUDE_DIR and X2_LIBRARY to your licensed MYLAPS SDK files.")
endif()

add_executable(marathon-x2 reader.cpp)
target_compile_features(marathon-x2 PRIVATE cxx_std_17)
target_include_directories(marathon-x2 SYSTEM PRIVATE "${X2_INCLUDE_DIR}")
target_link_libraries(marathon-x2 PRIVATE "${X2_LIBRARY}")
