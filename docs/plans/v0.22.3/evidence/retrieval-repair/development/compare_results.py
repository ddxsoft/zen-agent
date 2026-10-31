from pathlib import Path
import json,re,sys

output = Path(sys.argv[1])
baseline = Path('docs/plans/v0.22.3/evidence/m3/t4/v2')
def rows(directory):
    return [json.loads(line) for line in (directory/'results.jsonl').read_text().splitlines()]
def aggregate(data):
    result = {}
    for kind in ('memory','file','history'):
        group=[r for r in data if r['source_kind']==kind]
        metric='semantic' if kind=='memory' else 'metrics'
        ids={'memory':'semantic_ids','file':'ranked_ids','history':'ranked'}[kind]
        answerable=[r for r in group if r['answerable']]
        result[kind]={
            'answerable':len(answerable),
            'hits_at_5':sum(r['measurement'][metric]['hit_at_k'] for r in answerable),
            'mean_ndcg_at_5':sum(r['measurement'][metric]['ndcg_at_k'] for r in answerable)/len(answerable),
            'unanswerable':sum(not r['answerable'] for r in group),
            'unanswerable_nonempty_retrieval_not_answer_errors':sum(bool(r['measurement'][ids]) for r in group if not r['answerable']),
            'languages':{lang:{'hits':sum(r['measurement'][metric]['hit_at_k'] for r in answerable if r['language']==lang),'cases':sum(r['language']==lang for r in answerable)} for lang in sorted({r['language'] for r in answerable})},
        }
    return result

old,new=rows(baseline),rows(output)
old_by_id={r['case_id']:r for r in old}
changes={'gained':[],'lost':[]}
for row in new:
    metric='semantic' if row['source_kind']=='memory' else 'metrics'
    before=old_by_id[row['case_id']]['measurement'][metric]['hit_at_k']
    after=row['measurement'][metric]['hit_at_k']
    if row['answerable'] and before!=after:
        changes['gained' if after else 'lost'].append({'case_id':row['case_id'],'source_kind':row['source_kind'],'language':row['language']})

corpus=json.loads(Path('crates/zen-agent-app/tests/fixtures/v0223_retrieval/holdout.json').read_text())
docs={d['id']:d for d in corpus['documents']}
case_by_id={c['case_id']:c for c in corpus['cases']}
misses=[]
for row in new:
    if row['source_kind']!='history' or not row['answerable'] or row['measurement']['metrics']['hit_at_k']:
        continue
    case=case_by_id[row['case_id']]
    identifiers=re.findall(r'[A-Za-z][A-Za-z0-9_]*_[A-Za-z0-9_]+',case['query'])
    absent=[word for word in identifiers if all(word.lower() not in docs[id]['content'].lower() for id in case['relevance'])]
    misses.append({'case_id':row['case_id'],'critical_exact':case['critical_exact'],'query':case['query'],'query_identifiers_absent_from_relevant_original_messages':absent})

summary=json.loads((output/'summary.json').read_text())
execution=json.loads((output/'execution.json').read_text(encoding='utf-8-sig'))
components=[s for s in execution['steps'] if s['name']!='qualification']
result={
    'before':aggregate(old),'after':aggregate(new),'hit_changes':changes,
    'remaining_history_misses':misses,
    'components_executed':len(components),
    'passing_component_executions':sum(s['passed'] for s in components),
    'unique_passing_test_names':len({t['name'] for s in components for t in s['tests'] if t['status']=='ok'}),
    'failed_component_executions':sum(s['failed'] for s in components),
    'ignored_rust_tests':sum(s['ignored'] for s in components),
    'partial_skips':[{ 'step':s['name'],'notes':s['partial_skips']} for s in components if s.get('partial_skips')],
    'nonpass_gates':[g for g in summary['gates'] if g['status']!='pass'],
    'source_binding_sha256':summary['source_binding']['sha256'],
    'corpus_sha256':summary['corpus_sha256'],'results_sha256':summary['results_sha256'],
    'qualification_passed':summary['qualification_passed'],
    'implementation_complete':summary['implementation_complete'],'release_ready':summary['release_ready'],
}
destination=Path('target/v0223-eval/retrieval-repair-20261031')/('comparison-'+output.name+'.json')
destination.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
print(json.dumps({k:v for k,v in result.items() if k not in ('remaining_history_misses','hit_changes')},ensure_ascii=False))
