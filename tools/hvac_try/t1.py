# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t1','empty.ddc')
rooms=[]
for L in ('Level 1','Level 2','Level 3'):
    rooms+= [dict(name=f'{L[-1]}01 Living',level=L,polygon=[[0,0],[6,0],[6,8],[0,8]],use='living',doors=[dict(edge=1)],windows=[dict(edge=0)]),
             dict(name=f'{L[-1]}02 Bed',level=L,polygon=[[6,0],[10,0],[10,8],[6,8]],use='bedroom',windows=[dict(edge=1)])]
p.call('author_scene',dict(title='House shell',levels=[dict(name=f'Level {i+1}',elevation=3.0*i,height=3.0,mode='merge') for i in range(3)],rooms=rooms,roofs=[dict(level='Level 3',kind='flat',polygon=[[0,0],[10,0],[10,8],[0,8]],offset=3.0)]),show=200)
p.call('create_elements',dict(title='Radiator type',cat='comp_type',items=[dict(name='R22 1200x600',family='Radiator',values=dict(Length=1.2,Height=0.6))]),show=200)
p.call('create_elements',dict(title='Radiators',cat='comp',items=[dict(type='R22 1200x600',at=[2,0,0],host=f'wall:{w+7*(L-1)}',level=L) for L in (1,2,3) for w in (1,5)]),show=200)
for s,x,c in (('Heating flow',5.5,'Supply'),('Heating return',5.8,'Return')):
  for L in (1,2,3):
    r=p.call('route_mep',dict(title=f'{s} L{L}',kind='heating',level=L,system=s,**{'from':{'riser':[x,0.6]}},to=[f'comp:{i}/{c}' for i in (2*L-1,2*L)]),show=0)
    print(s,L,p.last.get('saved'),json.dumps(r)[:700])
p.call('query_elements',{'filter':'mep'},show=1200)
