// Fails when the given git range (a..b) contains a merge commit: history on develop and main is linear.
import { execFileSync, spawnSync } from 'node:child_process';

const range = process.argv[2];
if (!range) {
    console.error('usage: node tools/scripts/check-linear.mjs <base>..<head>');
    process.exit(2);
}
// A branch's first push has an all-zero "before" sha, and a force push has one that the clone doesn't
// hold: check the whole history up to the head.
const [base, head] = range.split('..');
const known =
    spawnSync('git', ['cat-file', '-e', `${base}^{commit}`]).status === 0;
const target = known ? range : head;
const merges = execFileSync('git', ['rev-list', '--merges', target], {
    encoding: 'utf8',
})
    .split('\n')
    .filter(Boolean);
if (merges.length) {
    console.error(
        `Merge commits are not allowed (history is linear):\n${merges.join('\n')}`,
    );
    process.exit(1);
}
