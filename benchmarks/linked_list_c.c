// linked_list_c — C reference for linked_list.bv
#include <stdlib.h>
#include <stdio.h>

typedef struct Node { long val; struct Node* next; } Node;

int main(void) {
    const char* env = getenv("BOUND");
    long n = env ? atol(env) : 50000000L;
    Node* head = NULL;
    long count = 0, sum = 0;
    for (; count < n; count++) {
        Node* node = malloc(sizeof(Node));
        node->val = count;
        node->next = head;
        head = node;
        sum += node->val;
        if ((count + 1) % 5000000 == 0)
            fprintf(stdout, "%ld\n", sum);
    }
    printf("%ld\n", sum);
    // 2026-12-23 (WP-C, benchmark validity): mirror Briev's explicit release
    // and checksum traversal so both sides reclaim the same list.
    long walked = 0;
    while (head) {
        Node* next = head->next;
        walked += head->val;
        free(head);
        head = next;
    }
    printf("%ld\n", walked);
    return 0;
}
