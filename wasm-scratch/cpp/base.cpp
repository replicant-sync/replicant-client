#include <cstdio>
#include <stdexcept>
int main(int c,char**){try{if(c>9)throw std::runtime_error("x");}catch(...){}std::printf("hi\n");}
