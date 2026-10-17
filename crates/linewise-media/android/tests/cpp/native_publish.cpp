#include "../../src/main/cpp/native_publish.hpp"
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>

std::string read(const std::string &path) {
    std::ifstream input(path, std::ios::binary);
    return std::string(std::istreambuf_iterator<char>(input), {});
}
void write(const std::string &path, const std::string &value) {
    std::ofstream output(path, std::ios::binary); output << value;
    if (!output) throw std::runtime_error("fixture write failed");
}
int main(int argc, char **argv) {
    if (argc != 2) return 2;
    try {
        using linewise::PublishResult;
        const std::string directory = argv[1], from = directory + "/source", to = directory + "/target";
        write(from, "complete exact bytes");
        if (linewise::publish_no_replace(from.c_str(), to.c_str()) != PublishResult::Published ||
            read(to) != "complete exact bytes" || access(from.c_str(), F_OK) == 0)
            throw std::runtime_error("new target publication failed");
        write(from, "second evidence preserved");
        if (linewise::publish_no_replace(from.c_str(), to.c_str()) != PublishResult::Exists ||
            read(to) != "complete exact bytes" || read(from) != "second evidence preserved")
            throw std::runtime_error("collision overwrote/lost evidence");
        const std::string absent = directory + "/absent", unused = directory + "/unused";
        if (linewise::publish_no_replace(absent.c_str(), unused.c_str()) != PublishResult::Failed || access(unused.c_str(), F_OK) == 0)
            throw std::runtime_error("missing source became successful");
        for (int error : {ENOSYS, EINVAL, EOPNOTSUPP})
            if (linewise::publish_error(error) != PublishResult::Unsupported) throw std::runtime_error("unsupported was not refused");
        if (linewise::publish_error(EACCES) != PublishResult::Failed) throw std::runtime_error("permission error became success");
        std::cout << "NATIVE_PUBLISH_OK cases=7 atomic_no_replace=true models_run=0\n";
        return 0;
    } catch (const std::exception &error) { std::cerr << error.what() << '\n'; return 1; }
}
