# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t4','empty.ddc')
p.call('author_scene',dict(title='Flat',levels=[dict(name='Level 1',elevation=0.0,height=3.0,mode='merge')],rooms=[dict(name='01 Living',level='Level 1',polygon=[[0,0],[6,0],[6,5],[0,5]])]),show=80)
M='''family UFH Manifold
category equipment
host none
ifc IfcPipeFitting
param Width length type 0.5m
param Height length type 0.3m
type "3 loops"
extrude Body rect(-Width/2, -40mm, Width/2, 40mm) z(0, Height)
connector MainFlow pipe heating at(-Width/2, 0, 200mm) dir(-1, 0, 0) size(25mm)
connector MainReturn pipe heating at(-Width/2, 0, 60mm) dir(-1, 0, 0) size(25mm)
connector L1F pipe heating at(-100mm, 0, 0) dir(0, 0, -1) size(15mm)
connector L1R pipe heating at(100mm, 0, 0) dir(0, 0, -1) size(15mm)
'''
p.call('load_family',{'title':'Manifold','def':M},show=600)
p.call('place_fixtures',dict(title='Manifold',level=1,items=[dict(family='UFH Manifold',type='3 loops',at=[0.6,0.3,0.4])]),show=250)
p.call('route_mep',dict(title='Loop',kind='heating',level=1,system='UFH loop 1',**{'from':{'port':'comp:1/L1F'}},to=['comp:1/L1R']),show=600)
pts=[[0.5,0.3,0.4],[0.5,0.3,0.05]]
for i in range(11):
    y=0.5+0.4*i; pts+= [[0.5,y,0.05],[5.5,y,0.05]] if i%2==0 else [[5.5,y,0.05],[0.5,y,0.05]]
p.call('query_elements',{'filter':'mep'},show=250)
p.call('create_elements',dict(title='Loop by points',cat='mep',items=[dict(system='mep_system:1',domain='pipe',dn=15,material='PEX',points=pts,level=1)]),show=500)
p.call('create_elements',dict(title='Loop by points',cat='mep',items=[dict(system='mep_system:1',domain='pipe',dn=15,material='PEX',points=[[1,1,0.05],[5,1,0.05]],level=1)]),show=500)
p.call('route_mep',dict(title='Feed',kind='heating',level=1,system='UFH flow',**{'from':{'riser':[3,0.5]}},to=['comp:1/MainFlow']),show=350)
p.call('route_mep',dict(title='Feed',kind='heating',level=1,system='UFH return',**{'from':{'riser':[3.3,0.5]}},to=['comp:1/MainReturn']),show=350)
