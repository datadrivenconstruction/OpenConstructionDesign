# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t4')
pts=[]
for i in range(11):
    y=0.5+0.4*i; pts+= [[0.5,y,0.05],[5.5,y,0.05]] if i%2==0 else [[5.5,y,0.05],[0.5,y,0.05]]
p.call('create_elements',dict(title='Loop by points',cat='mep',items=[dict(system='mep_system:1',domain='pipe',dn=16,material='pp',points=pts,level=1)]),show=350)
p.call('create_elements',dict(title='Loop by points',cat='mep',items=[dict(system='mep_system:1',domain='pipe',dn=15,material='pp',points=[[0.5,0.3,0.4]]+[[0.5,0.3,0.05]]+pts+[[0.7,4.5,0.05],[0.7,0.3,0.05],[0.7,0.3,0.4]],level=1)]),show=350)
p.call('query_elements',{'filter':'mep'},show=400)
p.call('move_elements',dict(title='mv',target={'refs':['comp:1']},by=[0,0.1]),show=300)
